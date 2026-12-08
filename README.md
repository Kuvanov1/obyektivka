# Obyektivka Telegram boti

Bot anketadan Word va PDF hujjatlarini tayyorlaydi. Rust ilovasi Telegram long polling orqali ishlaydi, Word uchun `template.docx` shablonini qo‘llaydi va PDF uchun LibreOffice Writer’dan foydalanadi.

## Lokal ishga tushirish

Ubuntu’da Rust 1.96 yoki yangirog‘i va C linker kerak. Rust’ni [rustup](https://rustup.rs/) orqali o‘rnatish mumkin.

```bash
sudo apt update
sudo apt install git build-essential libreoffice-writer fonts-liberation
git clone https://github.com/Kuvanov1/obyektivka.git
cd obyektivka
cargo build --release --locked

# BotFather tokenini yashirin kiritish
read -rsp 'BOT_TOKEN: ' BOT_TOKEN
printf '\n'
export BOT_TOKEN
./target/release/obyektivka
```

Lokal sinov uchun alohida bot tokenini ishlating. Bitta token bilan bir vaqtda bitta polling jarayoni ishlashi kerak. Lokal rejimda PDF `soffice` orqali tayyorlanadi. Agar bajariladigan fayl boshqacha joyda bo‘lsa, uning yo‘lini `SOFFICE` orqali bering.

## Ubuntu 24.04 serverida Rust + UNO

Serverda ikkita doimiy LibreOffice jarayoni ishlaydi. Rust bot so‘rovlarni mahalliy Unix soketlari orqali ularga uzatadi. Har bir jarayon o‘z profilida PDFlarni ketma-ket tayyorlaydi.

### 1. Paketlar va foydalanuvchilar

Quyidagi buyruqlar repozitoriy katalogidan bajariladi. Binary’ni server arxitekturasi va Ubuntu versiyasiga mos muhitda yig‘ing.

```bash
sudo apt update
sudo apt install build-essential libreoffice-writer fonts-liberation python3-uno
cargo build --release --locked

getent passwd obyektivka >/dev/null || sudo useradd --system --user-group --no-create-home --shell /usr/sbin/nologin obyektivka
getent passwd obyektivka-renderer >/dev/null || sudo useradd --system --no-create-home --gid obyektivka --shell /usr/sbin/nologin obyektivka-renderer
```

### 2. Release fayllari

UNO ishga tushganda sinov hujjatini bir marta PDFga aylantiradi. Quyidagi hujjat faqat sintetik matndan tuziladi va bot chatiga yuborilmaydi.

```bash
workdir=$(mktemp -d)
printf '%s\n' 'Obyektivka UNO warmup' > "$workdir/warmup.txt"
soffice "-env:UserInstallation=file://$workdir/lo" --headless \
  --convert-to 'docx:Office Open XML Text' --outdir "$workdir" "$workdir/warmup.txt"

release="/opt/obyektivka/releases/rust-$(date -u +%Y%m%d-%H%M%S)"
sudo install -d -m 0755 "$release"
sudo install -m 0755 target/release/obyektivka "$release/obyektivka"
sudo install -m 0644 deploy/uno_worker.py "$release/uno_worker.py"
sudo install -m 0644 "$workdir/warmup.docx" "$release/warmup.docx"
sudo ln -sfnT "$release" /opt/obyektivka/rust-current
```

### 3. Token va systemd servislari

Token faylini root uchun yopiq katalogda saqlang. `sudoedit` orqali faylga bitta `BOT_TOKEN=...` qatorini yozing.

```bash
sudo install -d -m 0700 /etc/obyektivka
sudo touch /etc/obyektivka/bot.env
sudo chmod 0600 /etc/obyektivka/bot.env
sudoedit /etc/obyektivka/bot.env
```

Yangi serverda asosiy systemd unitini yarating. Agar shu nomli servis oldindan bo‘lsa, uning unitini saqlang va keyingi blokdagi Rust drop-in faylidan foydalaning. Mavjud bot servisi `obyektivka` guruhi orqali UNO soketlariga kira olishi va `EnvironmentFile` orqali `BOT_TOKEN` olishi kerak.

```bash
sudo tee /etc/systemd/system/obyektivka.service >/dev/null <<'UNIT'
[Unit]
Description=Obyektivka Telegram bot
Wants=network-online.target
After=network-online.target

[Service]
Type=simple
User=obyektivka
Group=obyektivka
StateDirectory=obyektivka
StateDirectoryMode=0700
Environment=HOME=/var/lib/obyektivka
EnvironmentFile=/etc/obyektivka/bot.env
ExecStart=/opt/obyektivka/rust-current/obyektivka
Restart=on-failure
RestartSec=5s
TimeoutStopSec=150s
UMask=0077
NoNewPrivileges=yes
PrivateTmp=yes
ProtectSystem=strict
ProtectHome=yes

[Install]
WantedBy=multi-user.target
UNIT
```

Bot uchun oldindan ishlayotgan boshqa polling jarayonini to‘xtatib, UNO ishchilarini, so‘ng botni ishga tushiring.

```bash
sudo install -m 0644 deploy/obyektivka-uno@.service /etc/systemd/system/
sudo install -d -m 0755 /etc/systemd/system/obyektivka.service.d
sudo install -m 0644 deploy/obyektivka-rust.conf \
  /etc/systemd/system/obyektivka.service.d/90-rust-uno.conf
sudo systemctl daemon-reload
sudo systemctl enable --now obyektivka-uno@1.service obyektivka-uno@2.service
sudo systemctl enable obyektivka.service
sudo systemctl restart obyektivka.service
sudo systemctl status obyektivka.service obyektivka-uno@1.service obyektivka-uno@2.service --no-pager
```

Loglarni ko‘rish uchun:

```bash
sudo journalctl -u obyektivka.service -u obyektivka-uno@1.service -u obyektivka-uno@2.service -n 50 --no-pager
```

Test chatida `/start` yuboring, kichik sinov anketasini to‘ldiring va Word hamda PDF ochilishini tekshiring. Lokal dasturga test API ulash uchun `TELOXIDE_API_URL` mavjud.

## Anketa oqimi

- `/start` anketa boshlaydi yoki joriy savolga qaytaradi. `/new` yangi anketa ochadi.
- `/stop`, `/cancel` yoki «Bekor qilish» joriy anketani bekor qiladi. `/help` yordam ko‘rsatadi.
- Tartib shaxsiy ma’lumotlar → rasm → ish tajribasi → qarindoshlar → «Tayyor». Tegishli bosqichda ish tajribasi yoki qarindoshlar bo‘limini o‘tkazib yuborish mumkin.
- Word avval yuboriladi. PDF vaqtinchalik xato bilan tugasa, «Tayyor» orqali PDFni qayta olish mumkin.

Anketalar shaxsiy chatda to‘ldiriladi. Faol anketalar RAMda saqlanadi. Harakatsiz anketa 30 daqiqadan keyin yoki servis qayta ishga tushganda tozalanadi. Rasm yuklash va Word yig‘ish parallel to‘rttagacha so‘rovni bajaradi, qolgan so‘rovlar navbatda kutadi. Botning UNO so‘rovi uchun umumiy muddat 120 soniya. Har bir UNO ishchisini systemd 65 soniyalik watchdog orqali nazorat qiladi.

`src/` Rust bot kodi, `deploy/` UNO va systemd fayllari, `bot.py` va `generator.py` esa avvalgi Python versiyasidir.
