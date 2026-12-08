import asyncio, logging, os, re, tempfile
from aiogram import Bot, Dispatcher, F, Router
from aiogram.filters import Command, CommandStart
from aiogram.fsm.context import FSMContext
from aiogram.fsm.state import State, StatesGroup
from aiogram.fsm.storage.memory import MemoryStorage, SimpleEventIsolation
from aiogram.types import (Message, FSInputFile, ReplyKeyboardMarkup, KeyboardButton,
                           ReplyKeyboardRemove)
from generator import build_docx, docx_to_pdf

TOKEN = os.getenv("BOT_TOKEN")  # @BotFather bergan token

SKIP = "Yo‘q"
# (kalit, savol, "Yo‘q" tugmasi bormi)
QUESTIONS = [
    ("fio",         "Familiya, ism va otangizning ismini yozing:\n(masalan: Sobitov Aziz Sobitxon o'g'li)", False),
    ("birth_date",  "Tug‘ilgan sana (masalan: 06.06.2006 yil):", False),
    ("birth_place", "Tug‘ilgan joyi (masalan: Toshkent viloyati, Angren shahri):", False),
    ("nationality", "Millatingiz:", False),
    ("party",       "Partiyaviyligi:", True),
    ("education",   "Ma’lumotingiz (masalan: Oliy / O‘rta maxsus / Tugallanmagan oliy):", False),
    ("university",  "Oliy/o‘quv muassasasi nomi:", True),
    ("speciality",  "Ma’lumoti bo‘yicha mutaxassisligi:", True),
    ("license",     "Haydovchilik guvohnomasi (Prava) toifasi:", True),
    ("degree",      "Ilmiy darajasi:", True),
    ("title",       "Ilmiy unvoni:", True),
    ("languages",   "Qaysi chet tillarini bilasiz? (masalan: Ingliz tili (B2))", True),
    ("military",    "Harbiy (maxsus) unvoni:", True),
    ("awards",      "Davlat mukofotlari bilan taqdirlanganmisiz (qanaqa):", True),
    ("deputy",      "Xalq deputatlari Kengashi deputatimi yoki boshqa saylanadigan organ a’zosimi:", True),
    ("phone",       "Telefon raqamingiz (masalan: +998 90-123-45-67):", False),
]
REL_FIELDS = [
    ("rel",     "Qarindoshligi (Otasi / Onasi / Akasi / Opasi / Singlisi / Ukasi / Rafiqasi ...):"),
    ("name",    "Familiyasi, ismi va otasining ismi:"),
    ("birth",   "Tug‘ilgan yili va joyi (masalan: 1978 yil, Toshkent viloyati Angren shahri):"),
    ("job",     "Ish joyi va lavozimi (vafot etgan bo‘lsa «Vafot etgan»):"),
    ("address", "Turar joyi (manzil):"),
]

class F_(StatesGroup):
    q = State(); photo = State(); work = State(); rel = State(); more = State()

def kb(*rows):
    return ReplyKeyboardMarkup(keyboard=[[KeyboardButton(text=t) for t in r] for r in rows],
                               resize_keyboard=True, one_time_keyboard=False)

router = Router()

async def ask_q(m: Message, st: FSMContext, i: int):
    key, text, can_skip = QUESTIONS[i]
    await st.update_data(i=i)
    await m.answer(text, reply_markup=kb([SKIP]) if can_skip else ReplyKeyboardRemove())

@router.message(CommandStart())
@router.message(Command("new"))
async def start(m: Message, state: FSMContext):
    await state.clear()
    await state.set_state(F_.q)
    await state.update_data(vals={}, work=[], relatives=[])
    await m.answer("Assalomu alaykum! Men sizga ma’lumotnoma (obyektivka) tayyorlab beraman — Word va PDF ko‘rinishida.\n"
                   "Bekor qilish uchun istalgan payt /new yuboring.")
    await ask_q(m, state, 0)

@router.message(F_.q, F.text)
async def got_q(m: Message, state: FSMContext):
    d = await state.get_data()
    i = d["i"]; key = QUESTIONS[i][0]
    vals = d["vals"]; vals[key] = m.text.strip()
    await state.update_data(vals=vals)
    if i + 1 < len(QUESTIONS):
        await ask_q(m, state, i + 1)
    else:
        await state.set_state(F_.photo)
        await m.answer("Endi 3x4 formatdagi rasmingizni yuboring (oddiy rasm sifatida, «fayl» emas).",
                       reply_markup=ReplyKeyboardRemove())

@router.message(F_.photo, F.photo)
async def got_photo(m: Message, state: FSMContext):
    await state.update_data(photo_file_id=m.photo[-1].file_id)
    await state.set_state(F_.work)
    await m.answer("Mehnat faoliyati. Har bir ish joyini alohida xabar qilib yozing:\n"
                   "<i>2022 - 2024 yy. — «Kompaniya» MChJ — Dasturchi</i>\n\n"
                   "Tugagach «Tugatish» ni bosing. Ish tajribangiz bo‘lmasa «Yo‘q» ni bosing.",
                   parse_mode="HTML", reply_markup=kb(["Tugatish", SKIP]))

@router.message(F_.photo)
async def need_photo(m: Message):
    await m.answer("Iltimos, rasm yuboring 🙂")

@router.message(F_.work, F.text)
async def got_work(m: Message, state: FSMContext):
    d = await state.get_data()
    t = m.text.strip()
    if t in ("Tugatish", SKIP):
        if t == SKIP: d["work"] = []
        elif not d["work"]:
            return await m.answer("Hech narsa kiritilmadi. Ish joyini yozing yoki «Yo‘q» ni bosing.")
        await state.update_data(work=d["work"], cur={}, ri=0)
        await state.set_state(F_.rel)
        await m.answer("Endi yaqin qarindoshlaringiz haqida (ota, ona, aka-opa, singil-uka va h.k.).\n"
                       "Har biri uchun 5 ta savol beraman.", reply_markup=ReplyKeyboardRemove())
        return await m.answer(REL_FIELDS[0][1])
    d["work"].append(t)
    await state.update_data(work=d["work"])
    await m.answer(f"✅ Qo‘shildi ({len(d['work'])}). Yana yozing yoki «Tugatish» ni bosing.")

@router.message(F_.rel, F.text)
async def got_rel(m: Message, state: FSMContext):
    d = await state.get_data()
    ri = d["ri"]; cur = d["cur"]
    cur[REL_FIELDS[ri][0]] = m.text.strip()
    if ri + 1 < len(REL_FIELDS):
        await state.update_data(cur=cur, ri=ri + 1)
        return await m.answer(REL_FIELDS[ri + 1][1])
    rels = d["relatives"] + [cur]
    await state.update_data(relatives=rels, cur={}, ri=0)
    await state.set_state(F_.more)
    await m.answer(f"✅ {cur['rel']} qo‘shildi (jami {len(rels)}). Yana qarindosh qo‘shamizmi?",
                   reply_markup=kb(["Yana qo‘shish", "Tayyor"]))

@router.message(F_.more, F.text)
async def more(m: Message, state: FSMContext):
    if m.text == "Yana qo‘shish":
        await state.set_state(F_.rel)
        return await m.answer(REL_FIELDS[0][1], reply_markup=ReplyKeyboardRemove())
    if m.text != "Tayyor":
        return await m.answer("Tugmalardan birini tanlang.")
    await m.answer("⏳ Hujjat tayyorlanmoqda...", reply_markup=ReplyKeyboardRemove())
    d = await state.get_data()
    data = dict(d["vals"]); data["work"] = d["work"]; data["relatives"] = d["relatives"]
    try:
        with tempfile.TemporaryDirectory(prefix="obj_") as work_dir:
            photo_path = None
            if d.get("photo_file_id"):
                photo_path = os.path.join(work_dir, "photo.jpg")
                await m.bot.download(d["photo_file_id"], destination=photo_path)
            base = "_".join(data["fio"].split()[:2])
            base = re.sub(r"[/\\\x00-\x1f\x7f]", "_", base)
            base = base.encode("utf-8")[:200].decode("utf-8", errors="ignore")
            display_stem = f"{base}_Obyektivka" if base else "Obyektivka"
            docx_path = os.path.join(work_dir, "Obyektivka.docx")
            loop = asyncio.get_running_loop()
            await loop.run_in_executor(None, build_docx, data, photo_path, docx_path)
            await m.answer_document(
                FSInputFile(docx_path, filename=f"{display_stem}.docx"),
                caption="📄 Word variant",
            )
            pdf_path = await loop.run_in_executor(None, docx_to_pdf, docx_path)
            await m.answer_document(
                FSInputFile(pdf_path, filename=f"{display_stem}.pdf"),
                caption="📕 PDF variant\n\nYangi hujjat uchun /new",
            )
    except Exception:
        logging.exception("generate failed")
        await m.answer("Kechirasiz, hujjat yaratishda xatolik bo‘ldi. /new orqali qayta urinib ko‘ring.")
    finally:
        await state.clear()

async def main():
    logging.basicConfig(level=logging.INFO)
    if not TOKEN:
        raise SystemExit("BOT_TOKEN o‘rnatilmagan: export BOT_TOKEN=123:ABC...")
    bot = Bot(TOKEN)
    dp = Dispatcher(storage=MemoryStorage(), events_isolation=SimpleEventIsolation())
    dp.include_router(router)
    await dp.start_polling(bot)

if __name__ == "__main__":
    asyncio.run(main())
