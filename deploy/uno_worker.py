#!/usr/bin/python3
"""Render DOCX files through one persistent LibreOffice instance."""

import argparse
import os
from pathlib import Path
import signal
import socket
import stat
import struct
import subprocess
import sys
import tempfile
import time
import zipfile

import uno
from com.sun.star.beans import PropertyValue


MAX_BYTES = 32 * 1024 * 1024
MAX_RENDERS = 200


class InvalidDocument(Exception):
    pass


def property_value(name, value):
    prop = PropertyValue()
    prop.Name = name
    prop.Value = value
    return prop


def notify(message):
    address = os.environ.get("NOTIFY_SOCKET")
    if address:
        if address.startswith("@"):
            address = "\0" + address[1:]
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as sock:
            sock.sendto(message.encode(), address)


def connect_desktop(process, pipe):
    local = uno.getComponentContext()
    resolver = local.ServiceManager.createInstanceWithContext(
        "com.sun.star.bridge.UnoUrlResolver", local
    )
    address = f"uno:pipe,name={pipe};urp;StarOffice.ComponentContext"
    deadline = time.monotonic() + 20
    while process.poll() is None and time.monotonic() < deadline:
        try:
            remote = resolver.resolve(address)
        except Exception:
            time.sleep(0.1)
        else:
            return remote.ServiceManager.createInstanceWithContext(
                "com.sun.star.frame.Desktop", remote
            )
    raise RuntimeError("LibreOffice did not become ready")


def render(desktop, source, target):
    try:
        with zipfile.ZipFile(source) as package:
            names = set(package.namelist())
    except zipfile.BadZipFile as error:
        raise InvalidDocument from error
    if not {"[Content_Types].xml", "word/document.xml"} <= names:
        raise InvalidDocument

    options = (
        property_value("Hidden", True),
        property_value("ReadOnly", True),
        property_value("MacroExecutionMode", uno.getConstantByName(
            "com.sun.star.document.MacroExecMode.NEVER_EXECUTE"
        )),
        property_value("UpdateDocMode", uno.getConstantByName(
            "com.sun.star.document.UpdateDocMode.NO_UPDATE"
        )),
    )
    document = desktop.loadComponentFromURL(source.as_uri(), "_blank", 0, options)
    if document is None:
        raise InvalidDocument
    try:
        document.storeToURL(
            target.as_uri(), (property_value("FilterName", "writer_pdf_Export"),)
        )
    finally:
        document.close(True)

    if target.stat().st_size > MAX_BYTES:
        raise InvalidDocument
    data = target.read_bytes()
    if not data.startswith(b"%PDF-"):
        raise RuntimeError("invalid PDF export")
    return data


def receive(connection):
    with connection.makefile("rb") as reader:
        header = reader.read(4)
        if len(header) < 4:
            raise EOFError
        size = struct.unpack(">I", header)[0]
        if not 0 < size <= MAX_BYTES:
            raise InvalidDocument
        data = reader.read(size)
        if len(data) != size:
            raise EOFError
        return data


def send_response(connection, data):
    try:
        connection.sendall(data)
    except OSError:
        # A caller that timed out or cancelled no longer needs the result.
        pass


def serve_request(connection, desktop, runtime):
    try:
        data = receive(connection)
    except InvalidDocument:
        send_response(connection, b"\x01")
        return 0
    except (OSError, EOFError):
        return 0

    notify("WATCHDOG=1")
    try:
        with tempfile.TemporaryDirectory(prefix="job-", dir=runtime) as job:
            source = Path(job) / "source.docx"
            source.write_bytes(data)
            pdf = render(desktop, source, Path(job) / "output.pdf")
    except InvalidDocument:
        send_response(connection, b"\x01")
        return 1
    except Exception as error:
        print(f"UNO conversion failed: {type(error).__name__}", file=sys.stderr)
        send_response(connection, b"\x02")
        raise
    send_response(connection, b"\x00" + struct.pack(">I", len(pdf)))
    send_response(connection, pdf)
    return 1


def clear_stale_socket(path):
    try:
        mode = path.lstat().st_mode
    except FileNotFoundError:
        return
    if not stat.S_ISSOCK(mode):
        raise RuntimeError("worker socket location is occupied")
    with socket.socket(socket.AF_UNIX) as probe:
        probe.settimeout(1)
        try:
            probe.connect(str(path))
        except (ConnectionRefusedError, FileNotFoundError):
            path.unlink(missing_ok=True)
        else:
            raise RuntimeError("worker socket already has a listener")


def serve(path, warmup):
    os.umask(0o077)
    pipe = f"obyektivka-{os.getpid()}"
    clear_stale_socket(path)
    with tempfile.TemporaryDirectory(prefix="office-", dir=path.parent) as work:
        runtime = Path(work)
        process = subprocess.Popen(
            [
                "/usr/bin/soffice",
                f"-env:UserInstallation={(runtime / 'profile').as_uri()}",
                "--headless",
                "--norestore",
                "--nodefault",
                f"--accept=pipe,name={pipe};urp;StarOffice.ServiceManager",
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        try:
            desktop = connect_desktop(process, pipe)
            if warmup is not None:
                target = runtime / "warmup.pdf"
                render(desktop, warmup, target)
                target.unlink()

            with socket.socket(socket.AF_UNIX) as listener:
                listener.bind(str(path))
                try:
                    path.chmod(0o660)
                    listener.listen(128)
                    listener.settimeout(2)
                    notify("READY=1\nWATCHDOG=1")
                    print("UNO worker ready", flush=True)
                    count = 0
                    while count < MAX_RENDERS and process.poll() is None:
                        notify("WATCHDOG=1")
                        try:
                            connection, _ = listener.accept()
                        except TimeoutError:
                            continue
                        with connection:
                            connection.settimeout(8)
                            count += serve_request(connection, desktop, runtime)
                finally:
                    path.unlink(missing_ok=True)
            if process.poll() is not None:
                raise RuntimeError("LibreOffice exited")
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def terminate(_signum, _frame):
    raise KeyboardInterrupt


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("socket", type=Path)
    parser.add_argument("--warmup", type=Path)
    args = parser.parse_args()
    if not args.socket.is_absolute():
        parser.error("socket path must be absolute")
    signal.signal(signal.SIGTERM, terminate)
    try:
        serve(args.socket, args.warmup.resolve() if args.warmup else None)
    except KeyboardInterrupt:
        return 0
    except Exception as error:
        print(f"UNO worker stopped: {type(error).__name__}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
