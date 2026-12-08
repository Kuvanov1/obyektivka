"""Obyektivka generatori: template.docx + ma'lumotlar + rasm -> DOCX va PDF."""
import copy, io, os, re, shutil, subprocess, tempfile, zipfile
import docx
from docx.oxml.ns import qn
from PIL import Image, ImageOps

TEMPLATE = os.path.join(os.path.dirname(__file__), "template.docx")
PHOTO_RATIO = 892810 / 1094740  # kenglik / balandlik (asl shablondagi rasm)


def _replace_in_par(p, mapping):
    """Paragrafdagi {{kalit}} larni almashtiradi (shablonda har paragraf bitta/ikki run)."""
    for r in p.runs:
        for t in r._r.findall(qn("w:t")):
            if t.text and "{{" in t.text:
                t.text = re.sub(r"\{\{(\w+)\}\}", lambda m: str(mapping.get(m.group(1), "")), t.text)
                t.set("{http://www.w3.org/XML/1998/namespace}space", "preserve")


def _prepare_photo(src_path) -> bytes:
    """Rasmni 3x4 nisbatga markazdan kesib JPEG qiladi."""
    img = Image.open(src_path)
    img = ImageOps.exif_transpose(img).convert("RGB")
    img = ImageOps.fit(img, (600, int(600 / PHOTO_RATIO)), Image.LANCZOS, centering=(0.5, 0.35))
    buf = io.BytesIO()
    img.save(buf, "JPEG", quality=92)
    return buf.getvalue()


def build_docx(data: dict, photo_path: str | None, out_path: str):
    """
    data = {
      fio, birth_date, birth_place, nationality, party, education, university,
      speciality, license, degree, title, languages, military, awards, deputy, phone,
      work: [str, ...],            # mehnat faoliyati qatorlari (bo'sh bo'lsa "Yo'q")
      relatives: [{rel,name,birth,job,address}, ...]
    }
    """
    d = docx.Document(TEMPLATE)
    mapping = {k: (v if v else "Yo‘q") for k, v in data.items() if isinstance(v, str)}
    mapping["fio"] = data["fio"].upper()
    mapping["phone"] = data.get("phone", "")

    # --- Oddiy paragraflar (avval almashtiriladi; {{work}} paragrafi element
    # identikligi bo'yicha chetlab o'tiladi, foydalanuvchi matni qayta ishlanmaydi)
    wp = next(p for p in d.paragraphs if "{{work}}" in p.text)
    for p in d.paragraphs:
        if p._p is wp._p:
            continue
        _replace_in_par(p, mapping)

    # --- Mehnat faoliyati: {{work}} paragrafini ko'paytirish
    work = [w for w in data.get("work", []) if w.strip()] or ["Yo’q"]
    prev = wp
    for i, line in enumerate(work):
        if i == 0:
            tgt = wp
        else:
            new = copy.deepcopy(wp._p)
            prev._p.addnext(new)
            tgt = docx.text.paragraph.Paragraph(new, wp._parent)
        for t in tgt._p.iter(qn("w:t")):
            t.text = line
            t.set("{http://www.w3.org/XML/1998/namespace}space", "preserve")
        # qatorlar orasi siqiq, oxirgisidan keyin kengroq
        tgt.paragraph_format.space_after = docx.shared.Pt(12 if i == len(work) - 1 else 4)
        prev = tgt

    # --- Qarindoshlar jadvali
    t = d.tables[0]
    tpl_tr = t.rows[1]._tr
    rels = data.get("relatives", []) or []
    for rel in rels:
        tr = copy.deepcopy(tpl_tr)
        tpl_tr.addprevious(tr)
        for tc, key in zip(tr.findall(qn("w:tc")), ["rel", "name", "birth", "job", "address"]):
            for tt in tc.iter(qn("w:t")):
                tt.text = rel.get(key, "") or ""
    t._tbl.remove(tpl_tr)

    # --- Rasm
    tmp = out_path + ".tmp.docx"
    d.save(tmp)
    if photo_path:
        jpg = _prepare_photo(photo_path)
        with zipfile.ZipFile(tmp) as zin, zipfile.ZipFile(out_path, "w", zipfile.ZIP_DEFLATED) as zout:
            for item in zin.infolist():
                buf = zin.read(item.filename)
                if item.filename == "word/media/image1.jpeg":
                    buf = jpg
                zout.writestr(item, buf)
        os.remove(tmp)
    else:
        os.replace(tmp, out_path)


def docx_to_pdf(docx_path: str) -> str:
    abs_path = os.path.abspath(docx_path)
    outdir = os.path.dirname(abs_path)
    pdf_path = os.path.splitext(abs_path)[0] + ".pdf"
    profile = tempfile.mkdtemp(prefix="lo_")
    try:
        subprocess.run(
            ["soffice", f"-env:UserInstallation=file://{profile}", "--headless",
             "--convert-to", "pdf", "--outdir", outdir, abs_path],
            check=True, timeout=120, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    finally:
        shutil.rmtree(profile, ignore_errors=True)
    if not os.path.isfile(pdf_path) or os.path.getsize(pdf_path) == 0:
        raise RuntimeError(f"soffice PDF yaratmadi yoki bo‘sh fayl: {pdf_path}")
    return pdf_path
