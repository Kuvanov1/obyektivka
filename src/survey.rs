//! In-memory questionnaire used by the Telegram bot.

use std::collections::BTreeMap;

/// "Yo‘q" skip/none button, exactly as in `bot.py`.
pub const SKIP: &str = "Yo‘q";
pub const NEW_SURVEY: &str = "📝 Yangi anketa";
pub const CANCEL_SURVEY: &str = "Bekor qilish";
pub const HOME_BUTTONS: &[&str] = &[NEW_SURVEY];
const FINISH_WORK: &str = "Tugatish";
const NO_WORK: &str = "Ish tajribam yo‘q";
const NO_RELATIVES: &str = "Qarindosh kiritmaslik";
const ADD_RELATIVE: &str = "Yana qo‘shish";
const READY: &str = "Tayyor";

/// (key, question, has "Yo‘q" skip button) — original order and wording.
const QUESTIONS: &[(&str, &str, bool)] = &[
    (
        "fio",
        "Familiya, ism va otangizning ismini yozing:\n(masalan: Sobitov Aziz Sobitxon)",
        false,
    ),
    (
        "birth_date",
        "Tug‘ilgan sana (masalan: 06.06.2006 yil):",
        false,
    ),
    (
        "birth_place",
        "Tug‘ilgan joyi (masalan: Toshkent viloyati, Angren shahri):",
        false,
    ),
    ("nationality", "Millatingiz:", false),
    ("party", "Partiyaviyligi:", true),
    (
        "education",
        "Ma’lumotingiz (masalan: Oliy / O‘rta maxsus / Tugallanmagan oliy):",
        false,
    ),
    ("university", "Oliy/o‘quv muassasasi nomi:", true),
    ("speciality", "Ma’lumoti bo‘yicha mutaxassisligi:", true),
    ("license", "Haydovchilik guvohnomasi (Prava) toifasi:", true),
    ("degree", "Ilmiy darajasi:", true),
    ("title", "Ilmiy unvoni:", true),
    (
        "languages",
        "Qaysi chet tillarini bilasiz? (masalan: Ingliz tili (B2))",
        true,
    ),
    ("military", "Harbiy (maxsus) unvoni:", true),
    (
        "awards",
        "Davlat mukofotlari bilan taqdirlanganmisiz (qanaqa):",
        true,
    ),
    (
        "deputy",
        "Xalq deputatlari Kengashi deputatimi yoki boshqa saylanadigan organ a’zosimi:",
        true,
    ),
    (
        "phone",
        "Telefon raqamingiz (masalan: +998 90-123-45-67):",
        false,
    ),
];

/// (key, question) for one relative; row order matches the generator:
/// [rel, name, birth, job, address].
const REL_FIELDS: &[(&str, &str)] = &[
    (
        "rel",
        "Qarindoshligi (Otasi / Onasi / Akasi / Opasi / Singlisi / Ukasi / Rafiqasi ...):",
    ),
    ("name", "Familiyasi, ismi va otasining ismi:"),
    (
        "birth",
        "Tug‘ilgan yili va joyi (masalan: 1978 yil, Toshkent viloyati Angren shahri):",
    ),
    (
        "job",
        "Ish joyi va lavozimi (vafot etgan bo‘lsa «Vafot etgan»):",
    ),
    ("address", "Turar joyi (manzil):"),
];

const KB_SKIP: &[&str] = &[SKIP];
const KB_WORK_EMPTY: &[&str] = &[NO_WORK];
const KB_WORK_FINISH: &[&str] = &[FINISH_WORK];
const KB_MORE: &[&str] = &[ADD_RELATIVE, READY];

const GREETING: &str = "Assalomu alaykum! Anketani to‘ldiring, Word va PDF hujjatlarini shu chatga yuboraman.\nTartib: shaxsiy ma’lumotlar → rasm → ish tajribasi → qarindoshlar.\nIstalgan payt «Bekor qilish»ni bosishingiz mumkin.";
const PHOTO_ASK: &str = "2/4 · Rasm\n3x4 rasmingizni Telegram’da rasm sifatida yuboring.";
const WORK_ASK: &str = "3/4 · Ish tajribasi\nHar bir ish joyini alohida xabarda yozing.\nMasalan: <i>2022–2024 — «Kompaniya» MChJ — dasturchi</i>\n\nIsh tajribangiz bo‘lmasa «Ish tajribam yo‘q»ni bosing.";
const NEED_PHOTO: &str = "Iltimos, rasm yuboring 🙂";
const EMPTY_WORK: &str = "Ish joyini yozing yoki «Ish tajribam yo‘q»ni bosing.";
const REL_INTRO: &str = "Har bir qarindosh uchun 5 ta savol bor.";
const CHOOSE_BUTTON: &str = "Tugmalardan birini tanlang.";

const MAX_ANSWER_BYTES: usize = 4096;
const MAX_WORK_BYTES: usize = 32 * 1024;
const MAX_RELATIVE_BYTES: usize = 64 * 1024;
const MAX_ROW_BYTES: usize = REL_FIELDS.len() * MAX_ANSWER_BYTES;
/// Max work entries / relatives kept per form.
const MAX_ITEMS: usize = 100;
/// Max chars of the relative label echoed in the confirmation message.
const MAX_REL_LABEL_CHARS: usize = 128;

const LONG_ANSWER_MSG: &str = "Javob juda uzun: bir xabar 4096 baytgacha bo‘lishi mumkin. Iltimos, qisqartirib qayta yuboring.";
const WORK_FULL_MSG: &str =
    "Ish joylari soni 100 taga yetdi. Davom etish uchun «Tugatish» ni bosing.";
const WORK_SIZE_MSG: &str =
    "Ish joylari matni hajm chegarasiga yetdi. Davom etish uchun «Tugatish» ni bosing.";
const REL_SIZE_MSG: &str =
    "Qarindoshlar matni hajm chegarasiga yetdi. Davom etish uchun «Tayyor» ni bosing.";
const REL_FULL_MSG: &str =
    "Qarindoshlar soni 100 taga yetdi. Davom etish uchun «Tayyor» ni bosing.";

/// Collected answers. `values` keys are the static [`QUESTIONS`] keys;
/// each relative row is [rel, name, birth, job, address].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    pub values: BTreeMap<&'static str, String>,
    pub work: Vec<String>,
    pub relatives: Vec<[String; 5]>,
}

/// Keyboard instruction for `main`, mirroring aiogram reply markup.
#[derive(Clone, Debug, PartialEq)]
pub enum Keyboard {
    /// No `reply_markup`: leave the current keyboard as is.
    Keep,
    /// `ReplyKeyboardRemove()`.
    Remove,
    /// One row of buttons, `resize_keyboard=True`, `one_time_keyboard=False`.
    Buttons(&'static [&'static str]),
}

/// One outgoing message. `html` selects `parse_mode="HTML"`.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub text: String,
    pub keyboard: Keyboard,
    pub html: bool,
}

/// Result of feeding one incoming message to [`Session::input`].
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// No handler matched in `bot.py`; send nothing.
    Ignore,
    /// Send these replies in order.
    Reply(Vec<Reply>),
    /// Questionnaire finished; `main` runs generation (see module docs).
    Generate,
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Question(usize),
    Photo,
    Work,
    Relative(usize),
    More,
}

/// One user's questionnaire session.
#[derive(Clone, Debug)]
pub struct Session {
    pub form: Form,
    pub photo_id: Option<String>,
    /// Set by `main` once the Word document was sent; preserved across retries.
    pub word_sent: bool,
    step: Step,
    /// The single pending relative, filled field by field.
    pending: [String; 5],
}

fn plain(text: impl Into<String>, keyboard: Keyboard) -> Reply {
    Reply {
        text: text.into(),
        keyboard,
        html: false,
    }
}

fn one(text: impl Into<String>, keyboard: Keyboard) -> Action {
    Action::Reply(vec![plain(text, keyboard)])
}

fn question_reply(i: usize) -> Reply {
    let (_, text, can_skip) = QUESTIONS[i];
    plain(
        format!(
            "1/4 · Shaxsiy ma’lumotlar · {}/{}\n{text}",
            i + 1,
            QUESTIONS.len()
        ),
        Keyboard::Buttons(if can_skip { KB_SKIP } else { &[] }),
    )
}

fn relative_reply(i: usize, allow_skip: bool) -> Reply {
    plain(
        format!(
            "4/4 · Qarindoshlar · {}/{}\n{}",
            i + 1,
            REL_FIELDS.len(),
            REL_FIELDS[i].1
        ),
        Keyboard::Buttons(if allow_skip { &[NO_RELATIVES] } else { &[] }),
    )
}

/// Confirmation echo only: keep the label within 128 chars (the stored
/// answer is untouched). The ellipsis makes the truncation explicit.
fn short_label(s: &str) -> String {
    if s.chars().count() <= MAX_REL_LABEL_CHARS {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(MAX_REL_LABEL_CHARS - 1).collect();
        out.push('…');
        out
    }
}

fn too_long(t: &str) -> bool {
    t.len() > MAX_ANSWER_BYTES
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    pub fn new() -> Self {
        Session {
            form: Form::default(),
            photo_id: None,
            word_sent: false,
            step: Step::Question(0),
            pending: Default::default(),
        }
    }

    /// Messages sent by `/start` / `/new` before any input: greeting, then
    /// the first question.
    pub fn first_messages() -> Vec<Reply> {
        vec![plain(GREETING, Keyboard::Keep), question_reply(0)]
    }

    pub fn current_prompt(&self) -> Reply {
        match self.step {
            Step::Question(index) => question_reply(index),
            Step::Photo => plain(PHOTO_ASK, Keyboard::Buttons(&[])),
            Step::Work => self.work_prompt(),
            Step::Relative(index) => {
                relative_reply(index, index == 0 && self.form.relatives.is_empty())
            }
            Step::More => plain(
                "Hujjatlarni olish uchun «Tayyor»ni bosing yoki qarindosh qo‘shing.",
                Keyboard::Buttons(KB_MORE),
            ),
        }
    }

    fn work_prompt(&self) -> Reply {
        if self.form.work.is_empty() {
            Reply {
                text: WORK_ASK.into(),
                keyboard: Keyboard::Buttons(KB_WORK_EMPTY),
                html: true,
            }
        } else {
            plain(
                "Yana ish joyini yozing yoki «Tugatish»ni bosing.",
                Keyboard::Buttons(KB_WORK_FINISH),
            )
        }
    }

    pub fn input(&mut self, text: Option<&str>, photo_id: Option<&str>) -> Action {
        let relevant_button = match text.map(str::trim) {
            Some(FINISH_WORK | NO_WORK) => matches!(self.step, Step::Work),
            Some(NO_RELATIVES) => matches!(self.step, Step::Relative(0)),
            Some(ADD_RELATIVE | READY) => matches!(self.step, Step::More),
            _ => true,
        };
        if !relevant_button {
            return Action::Reply(vec![self.current_prompt()]);
        }
        match self.step {
            Step::Question(i) => {
                let t = match text {
                    Some(t) => t.trim(),
                    None => return Action::Ignore,
                };
                if too_long(t) {
                    return one(LONG_ANSWER_MSG, Keyboard::Keep);
                }
                self.form.values.insert(QUESTIONS[i].0, t.to_string());
                if i + 1 < QUESTIONS.len() {
                    self.step = Step::Question(i + 1);
                    Action::Reply(vec![question_reply(i + 1)])
                } else {
                    self.step = Step::Photo;
                    Action::Reply(vec![self.current_prompt()])
                }
            }
            Step::Photo => {
                if let Some(id) = photo_id {
                    self.photo_id = Some(id.to_string());
                    self.step = Step::Work;
                    Action::Reply(vec![self.work_prompt()])
                } else {
                    one(NEED_PHOTO, Keyboard::Keep)
                }
            }
            Step::Work => {
                let t = match text {
                    Some(t) => t.trim(),
                    None => return Action::Ignore,
                };
                if t == FINISH_WORK || matches!(t, SKIP | NO_WORK) {
                    let empty = self.form.work.is_empty();
                    if t == FINISH_WORK && empty {
                        return one(EMPTY_WORK, Keyboard::Buttons(KB_WORK_EMPTY));
                    }
                    if t != FINISH_WORK && !empty {
                        return Action::Reply(vec![self.work_prompt()]);
                    }
                    self.pending = Default::default();
                    self.step = Step::Relative(0);
                    return Action::Reply(vec![
                        plain(REL_INTRO, Keyboard::Keep),
                        self.current_prompt(),
                    ]);
                }
                if too_long(t) {
                    return one(LONG_ANSWER_MSG, Keyboard::Keep);
                }
                if self.form.work.len() >= MAX_ITEMS {
                    return one(WORK_FULL_MSG, Keyboard::Keep);
                }
                let work_bytes = self.form.work.iter().map(String::len).sum::<usize>();
                if work_bytes + t.len() > MAX_WORK_BYTES {
                    return one(WORK_SIZE_MSG, Keyboard::Keep);
                }
                self.form.work.push(t.to_owned());
                one(
                    format!(
                        "✅ Qo‘shildi ({}). Yana yozing yoki «Tugatish» ni bosing.",
                        self.form.work.len()
                    ),
                    Keyboard::Buttons(KB_WORK_FINISH),
                )
            }
            Step::Relative(ri) => {
                let t = match text {
                    Some(t) => t.trim(),
                    None => return Action::Ignore,
                };
                if t == NO_RELATIVES {
                    if ri == 0 && self.form.relatives.is_empty() {
                        self.step = Step::More;
                        return one(
                            "Qarindoshlar bo‘limi o‘tkazildi. Hujjatlarni olish uchun «Tayyor»ni bosing.",
                            Keyboard::Buttons(KB_MORE),
                        );
                    }
                    return Action::Reply(vec![self.current_prompt()]);
                }
                if too_long(t) {
                    return one(LONG_ANSWER_MSG, Keyboard::Keep);
                }
                self.pending[ri] = t.to_string();
                if ri + 1 < REL_FIELDS.len() {
                    self.step = Step::Relative(ri + 1);
                    return Action::Reply(vec![self.current_prompt()]);
                }
                if self.form.relatives.len() >= MAX_ITEMS {
                    // Defensive: entry points already guard the cap.
                    self.pending = Default::default();
                    self.step = Step::More;
                    return one(REL_FULL_MSG, Keyboard::Buttons(KB_MORE));
                }
                let label = short_label(&self.pending[0]);
                self.form.relatives.push(std::mem::take(&mut self.pending));
                self.step = Step::More;
                one(
                    format!(
                        "✅ {} qo‘shildi (jami {}). Yana qarindosh qo‘shamizmi?",
                        label,
                        self.form.relatives.len()
                    ),
                    Keyboard::Buttons(KB_MORE),
                )
            }
            Step::More => {
                // bot.py compares the raw text here (no strip).
                let t = match text {
                    Some(t) => t,
                    None => return Action::Ignore,
                };
                if t == ADD_RELATIVE {
                    if self.form.relatives.len() >= MAX_ITEMS {
                        return one(REL_FULL_MSG, Keyboard::Keep);
                    }
                    let relative_bytes = self
                        .form
                        .relatives
                        .iter()
                        .flatten()
                        .map(String::len)
                        .sum::<usize>();
                    if relative_bytes + MAX_ROW_BYTES > MAX_RELATIVE_BYTES {
                        return one(REL_SIZE_MSG, Keyboard::Keep);
                    }
                    self.pending = Default::default();
                    self.word_sent = false;
                    self.step = Step::Relative(0);
                    return Action::Reply(vec![self.current_prompt()]);
                }
                if t != READY {
                    return one(CHOOSE_BUTTON, Keyboard::Keep);
                }
                Action::Generate
            }
        }
    }
}
