# Obyektivka Telegram boti

## O‘rnatish
```bash
sudo apt install libreoffice-writer fonts-liberation   # PDF uchun (Times New Roman o‘rniga Liberation Serif)
pip install -r requirements.txt
export BOT_TOKEN="@BotFather bergan token"
python bot.py
```
Muhim: serverda `soffice` (LibreOffice) bo‘lishi shart. Times New Roman shrifti bo‘lsa PDF asl nusxaga yanada o‘xshaydi
(`sudo apt install ttf-mscorefonts-installer`).

## Fayllar
- `template.docx` — joy-belgili shablon ({{fio}}, {{birth_date}} ...). `make_template.py` uni asl obyektivkadan yasagan.
- `generator.py` — shablonni to‘ldirish, rasm almashtirish, DOCX -> PDF.
- `bot.py` — aiogram 3 bot (savol-javob dialogi).

Shablon dizaynini o‘zgartirmoqchi bo‘lsangiz template.docx ni Word’da ochib tahrirlang (joy-belgilarga tegmang).
