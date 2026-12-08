use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use futures_util::TryStreamExt;
use obyektivka::{
    document, pdf,
    survey::{Action, CANCEL_SURVEY, Form, HOME_BUTTONS, Keyboard, NEW_SURVEY, Reply, Session},
    uno::UnoPool,
};
use teloxide::{
    net::Download,
    prelude::*,
    types::{
        BotCommand, BotCommandScope, InputFile, KeyboardButton, KeyboardMarkup, KeyboardRemove, Me,
        ParseMode, ReplyMarkup,
    },
    update_listeners::Polling,
};
use tokio_util::task::TaskTracker;

const DRAFT_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_DRAFTS: usize = 256;
const MAX_PHOTO_BYTES: usize = 8 * 1024 * 1024;
const GENERATING: &str = "⏳ Hujjat tayyorlanmoqda...";
const FINISH_BUTTONS: &[&str] = &["Yana qo‘shish", "Tayyor"];
const BUSY: &str = "Bot band. Birozdan keyin qayta urinib ko‘ring.";
const API_TIMEOUT: Duration = Duration::from_secs(25);
const HELP: &str = "Anketa uchun /start yuboring.\n/new — yangidan boshlash\n/stop yoki /cancel — bekor qilish\nSavollarga shu chatda birma-bir javob bering.";

struct Draft {
    sequence: u64,
    touched: Instant,
    session: Session,
    generating: bool,
}

#[derive(Default)]
struct Drafts {
    entries: HashMap<ChatId, Draft>,
    sequence: u64,
}

impl Drafts {
    fn evict_expired(&mut self) {
        self.entries
            .retain(|_, draft| draft.generating || draft.touched.elapsed() < DRAFT_TTL);
    }
}

struct App {
    drafts: Mutex<Drafts>,
    jobs: TaskTracker,
    docx_slots: tokio::sync::Semaphore,
    uno: Option<UnoPool>,
}

enum Plan {
    Ignore,
    Reply(Vec<Reply>),
    Generate {
        sequence: u64,
        session: Box<Session>,
    },
}

fn answer(text: &str, keyboard: Keyboard) -> Plan {
    Plan::Reply(vec![Reply {
        text: text.into(),
        keyboard,
        html: false,
    }])
}

#[derive(Clone, Copy)]
enum Navigation {
    Start,
    New,
    Stop,
    Help,
    Unknown,
    Foreign,
}

fn navigation(text: &str, username: &str) -> Option<Navigation> {
    match text.trim() {
        NEW_SURVEY => return Some(Navigation::Start),
        CANCEL_SURVEY => return Some(Navigation::Stop),
        _ => {}
    }
    let token = text.split_whitespace().next()?.strip_prefix('/')?;
    let (command, target) = token.split_once('@').unwrap_or((token, username));
    if command.is_empty()
        || command.len() > 32
        || !command
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }
    if !target.eq_ignore_ascii_case(username) {
        return Some(Navigation::Foreign);
    }
    Some(match command {
        "start" => Navigation::Start,
        "new" => Navigation::New,
        "stop" | "cancel" => Navigation::Stop,
        "help" => Navigation::Help,
        _ => Navigation::Unknown,
    })
}

impl App {
    fn plan(&self, message: &Message, me: &Me) -> Plan {
        let chat = message.chat.id;
        let text = message.text();
        let action = text.and_then(|text| navigation(text, me.username()));
        let starts = matches!(action, Some(Navigation::Start | Navigation::New));

        if !message.chat.is_private() {
            return if starts {
                answer(
                    &format!(
                        "Anketani shaxsiy chatda to‘ldiring: https://t.me/{}",
                        me.username()
                    ),
                    Keyboard::Keep,
                )
            } else {
                Plan::Ignore
            };
        }

        let mut drafts = self.drafts.lock().expect("draft store poisoned");
        match action {
            Some(Navigation::Stop) => {
                let message = if drafts.entries.remove(&chat).is_some() {
                    "Anketa bekor qilindi. Qaytadan boshlash uchun «Yangi anketa»ni bosing."
                } else {
                    "Faol anketa yo‘q. Boshlash uchun «Yangi anketa»ni bosing."
                };
                return answer(message, Keyboard::Buttons(HOME_BUTTONS));
            }
            Some(Navigation::Help | Navigation::Unknown) => {
                let text = if matches!(action, Some(Navigation::Help)) {
                    HELP
                } else {
                    "Bu buyruq topilmadi. Mavjud buyruqlarni ko‘rish uchun /help yuboring."
                };
                let keyboard = if drafts.entries.contains_key(&chat) {
                    Keyboard::Keep
                } else {
                    Keyboard::Buttons(HOME_BUTTONS)
                };
                return answer(text, keyboard);
            }
            Some(Navigation::Foreign) => return Plan::Ignore,
            _ => {}
        }

        if starts {
            drafts.evict_expired();
            if matches!(action, Some(Navigation::Start))
                && let Some(draft) = drafts.entries.get_mut(&chat)
            {
                draft.touched = Instant::now();
                if draft.generating {
                    return answer(GENERATING, Keyboard::Buttons(&[]));
                }
                return Plan::Reply(vec![draft.session.current_prompt()]);
            }
            if drafts.entries.len() >= MAX_DRAFTS && !drafts.entries.contains_key(&chat) {
                return answer(BUSY, Keyboard::Remove);
            }
            drafts.sequence += 1;
            let sequence = drafts.sequence;
            drafts.entries.insert(
                chat,
                Draft {
                    sequence,
                    touched: Instant::now(),
                    session: Session::new(),
                    generating: false,
                },
            );
            return Plan::Reply(Session::first_messages());
        }

        let Some(draft) = drafts.entries.get_mut(&chat) else {
            return Plan::Ignore;
        };
        if draft.generating {
            return Plan::Ignore;
        }
        if draft.touched.elapsed() >= DRAFT_TTL {
            drafts.entries.remove(&chat);
            return answer(
                "Anketa muddati tugadi. Yangisini boshlash uchun /new yuboring.",
                Keyboard::Buttons(HOME_BUTTONS),
            );
        }

        draft.touched = Instant::now();
        let photo = message
            .photo()
            .and_then(|photos| photos.last())
            .map(|photo| photo.file.id.0.as_str());
        match draft.session.input(text, photo) {
            Action::Ignore => Plan::Ignore,
            Action::Reply(replies) => Plan::Reply(replies),
            Action::Generate => {
                draft.generating = true;
                Plan::Generate {
                    sequence: draft.sequence,
                    session: Box::new(draft.session.clone()),
                }
            }
        }
    }

    fn current(&self, chat: ChatId, sequence: u64) -> bool {
        self.drafts
            .lock()
            .expect("draft store poisoned")
            .entries
            .get(&chat)
            .is_some_and(|draft| draft.sequence == sequence)
    }

    fn finish(&self, chat: ChatId, sequence: u64, success: bool, word_sent: bool) -> bool {
        let mut drafts = self.drafts.lock().expect("draft store poisoned");
        let Some(draft) = drafts.entries.get_mut(&chat) else {
            return false;
        };
        if draft.sequence != sequence {
            return false;
        }
        if success {
            drafts.entries.remove(&chat);
        } else {
            draft.generating = false;
            draft.session.word_sent = word_sent;
            draft.touched = Instant::now();
        }
        true
    }
}

async fn handle(bot: Bot, message: Message, me: Me, app: Arc<App>) -> Result<()> {
    let chat = message.chat.id;
    match app.plan(&message, &me) {
        Plan::Ignore => {}
        Plan::Reply(replies) => {
            for reply in replies {
                send_reply(&bot, chat, reply).await?;
            }
        }
        Plan::Generate { sequence, session } => {
            let jobs = app.jobs.clone();
            jobs.spawn(async move {
                run_job(bot, chat, app, sequence, *session).await;
            });
        }
    }
    Ok(())
}

async fn send_reply(bot: &Bot, chat: ChatId, reply: Reply) -> Result<()> {
    let mut request = bot.send_message(chat, reply.text);
    match reply.keyboard {
        Keyboard::Keep => {}
        Keyboard::Remove => {
            request = request.reply_markup(ReplyMarkup::from(KeyboardRemove::new()));
        }
        Keyboard::Buttons(labels) => {
            request = request.reply_markup(keyboard_markup(labels));
        }
    }
    if reply.html {
        request = request.parse_mode(ParseMode::Html);
    }
    request
        .await
        .map_err(|_| anyhow::anyhow!("send Telegram message"))?;
    Ok(())
}

fn keyboard_markup(labels: &[&str]) -> KeyboardMarkup {
    let mut rows = Vec::new();
    if !labels.is_empty() {
        rows.push(
            labels
                .iter()
                .map(|label| KeyboardButton::new(*label))
                .collect(),
        );
    }
    if labels != HOME_BUTTONS {
        rows.push(vec![KeyboardButton::new(CANCEL_SURVEY)]);
    }
    KeyboardMarkup::new(rows).resize_keyboard()
}

async fn run_job(bot: Bot, chat: ChatId, app: Arc<App>, sequence: u64, mut session: Session) {
    let start = Instant::now();
    let result = generate(&bot, chat, &app, sequence, &mut session).await;
    let was_current = app.finish(chat, sequence, result.is_ok(), session.word_sent);
    if let Err(error) = result {
        if was_current {
            log::warn!(
                "Document generation failed after {:?}: {error}",
                start.elapsed()
            );
            let text = if session.word_sent {
                "Word yuborildi. PDF tayyorlashda xatolik bo‘ldi. Qayta urinish uchun «Tayyor»ni bosing."
            } else {
                "Hujjat yaratishda xatolik bo‘ldi. Qayta urinish uchun «Tayyor»ni bosing yoki /new yuboring."
            };
            let _ = send_reply(
                &bot,
                chat,
                Reply {
                    text: text.into(),
                    keyboard: Keyboard::Buttons(FINISH_BUTTONS),
                    html: false,
                },
            )
            .await;
        }
    } else if was_current {
        log::info!("Document generation finished in {:?}", start.elapsed());
    }
}

async fn generate(
    bot: &Bot,
    chat: ChatId,
    app: &App,
    sequence: u64,
    session: &mut Session,
) -> Result<()> {
    if !app.current(chat, sequence) {
        return Ok(());
    }
    send_reply(
        bot,
        chat,
        Reply {
            text: GENERATING.into(),
            keyboard: Keyboard::Buttons(&[]),
            html: false,
        },
    )
    .await?;

    let docx_slot = app
        .docx_slots
        .acquire()
        .await
        .context("acquire DOCX slot")?;
    if !app.current(chat, sequence) {
        return Ok(());
    }
    let download_start = Instant::now();
    let photo = match &session.photo_id {
        Some(id) => Some(download_photo(bot, id).await?),
        None => None,
    };
    log::debug!("Photo download took {:?}", download_start.elapsed());
    if !app.current(chat, sequence) {
        return Ok(());
    }

    let directory = tempfile::Builder::new()
        .prefix("obj_")
        .tempdir()
        .context("create job directory")?;
    let stem = display_stem(&session.form);
    let form = std::mem::take(&mut session.form);
    let docx_start = Instant::now();
    let (directory, docx) = tokio::task::spawn_blocking(move || -> Result<_> {
        let path = directory.path().join("Obyektivka.docx");
        document::build_docx(&form, photo.as_deref(), &path)
            .map_err(|_| anyhow::anyhow!("build DOCX"))?;
        Ok((directory, path))
    })
    .await
    .context("join DOCX worker")??;
    drop(docx_slot);
    log::debug!("DOCX generation took {:?}", docx_start.elapsed());

    if !app.current(chat, sequence) {
        return Ok(());
    }
    if !session.word_sent {
        bot.send_document(
            chat,
            InputFile::file(&docx).file_name(format!("{stem}.docx")),
        )
        .caption("📄 Word variant")
        .await
        .map_err(|_| anyhow::anyhow!("send Word document"))?;
        session.word_sent = true;
    }

    if !app.current(chat, sequence) {
        return Ok(());
    }
    let pdf_start = Instant::now();
    let pdf = match &app.uno {
        Some(pool) => pool.convert(&docx).await?,
        None => pdf::convert(&docx).await?,
    };
    log::debug!("PDF conversion took {:?}", pdf_start.elapsed());
    if app.current(chat, sequence) {
        bot.send_document(chat, InputFile::file(pdf).file_name(format!("{stem}.pdf")))
            .caption("📕 PDF variant")
            .reply_markup(keyboard_markup(HOME_BUTTONS))
            .await
            .map_err(|_| anyhow::anyhow!("send PDF document"))?;
    }
    drop(directory);
    Ok(())
}

async fn download_photo(bot: &Bot, id: &str) -> Result<Vec<u8>> {
    let file = bot
        .get_file(teloxide::types::FileId(id.to_owned()))
        .await
        .map_err(|_| anyhow::anyhow!("fetch Telegram photo information"))?;
    ensure!(
        file.meta.size == u32::MAX || file.meta.size as usize <= MAX_PHOTO_BYTES,
        "photo exceeds size limit"
    );

    let mut stream = Box::pin(bot.download_file_stream(&file.path));
    let mut photo = Vec::new();
    let copy = async {
        while let Some(chunk) = stream
            .try_next()
            .await
            .map_err(|_| anyhow::anyhow!("download Telegram photo"))?
        {
            ensure!(
                photo.len() + chunk.len() <= MAX_PHOTO_BYTES,
                "photo exceeds size limit"
            );
            photo.extend_from_slice(&chunk);
        }
        Ok(photo)
    };
    tokio::time::timeout(API_TIMEOUT, copy)
        .await
        .context("Telegram photo download timed out")?
}

fn display_stem(form: &Form) -> String {
    let Some(fio) = form.values.get("fio") else {
        return "Obyektivka".into();
    };
    let raw = fio.split_whitespace().take(2).collect::<Vec<_>>().join("_");
    let mut stem = String::new();
    for ch in raw.chars() {
        let ch = if ch == '/' || ch == '\\' || ch.is_control() {
            '_'
        } else {
            ch
        };
        if stem.len() + ch.len_utf8() > 200 {
            break;
        }
        stem.push(ch);
    }
    if !stem.is_empty() {
        stem.push('_');
    }
    stem.push_str("Obyektivka");
    stem
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("obyektivka=info"))
        .init();
    let token = std::env::var("BOT_TOKEN").context("BOT_TOKEN is required")?;
    ensure!(!token.trim().is_empty(), "BOT_TOKEN is empty");

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(API_TIMEOUT)
        .build()?;
    let mut bot = Bot::with_client(token, client);
    if let Ok(api_url) = std::env::var("TELOXIDE_API_URL") {
        bot = bot.set_api_url(api_url.parse().context("invalid TELOXIDE_API_URL")?);
    }
    let commands = bot
        .set_my_commands([
            BotCommand::new("start", "Anketani boshlash yoki davom ettirish"),
            BotCommand::new("new", "Yangi anketa ochish"),
            BotCommand::new("stop", "Anketani bekor qilish"),
            BotCommand::new("help", "Yordam"),
        ])
        .scope(BotCommandScope::AllPrivateChats);
    if !matches!(
        tokio::time::timeout(Duration::from_secs(5), commands.send()).await,
        Ok(Ok(_))
    ) {
        log::warn!("Could not update Telegram command menu");
    }
    let listener = Polling::builder(bot.clone())
        .limit(25)
        .timeout(Duration::from_secs(10))
        .build();
    let uno = UnoPool::from_env()?;
    match &uno {
        Some(pool) => log::info!("UNO pool configured with {} sockets", pool.sockets()),
        None => log::info!("UNO pool not configured; using local LibreOffice CLI"),
    }
    let app = Arc::new(App {
        drafts: Mutex::new(Drafts::default()),
        jobs: TaskTracker::new(),
        docx_slots: tokio::sync::Semaphore::new(4),
        uno,
    });
    let cleanup = tokio::spawn({
        let app = app.clone();
        async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                app.drafts
                    .lock()
                    .expect("draft store poisoned")
                    .evict_expired();
            }
        }
    });

    let mut dispatcher = Dispatcher::builder(bot, Update::filter_message().endpoint(handle))
        .dependencies(dptree::deps![app.clone()])
        .worker_queue_size(8)
        .error_handler(Arc::new(|_: anyhow::Error| async {
            log::warn!("Telegram reply failed");
        }))
        .build();

    let shutdown = dispatcher.shutdown_token();
    let mut termination = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("register SIGTERM")?;
    let signal = tokio::spawn(async move {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = termination.recv() => {},
        }
        // Dispatcher may still be performing its initial Telegram request.
        loop {
            if let Ok(stopped) = shutdown.shutdown() {
                stopped.await;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });

    log::info!("Starting polling");
    let result = dispatcher
        .try_dispatch_with_listener(
            listener,
            Arc::new(|_: teloxide::RequestError| async {
                log::warn!("Telegram polling request failed");
            }),
        )
        .await;
    signal.abort();
    cleanup.abort();
    app.jobs.close();
    app.jobs.wait().await;
    result.map_err(|_| anyhow::anyhow!("could not start Telegram polling"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_drafts_are_evicted_while_active_generation_is_retained() {
        let now = Instant::now();
        let draft = |sequence, touched, generating| Draft {
            sequence,
            touched,
            session: Session::new(),
            generating,
        };
        let mut drafts = Drafts {
            entries: HashMap::from([
                (ChatId(1), draft(1, now - DRAFT_TTL, false)),
                (ChatId(2), draft(2, now, false)),
                (ChatId(3), draft(3, now - DRAFT_TTL, true)),
            ]),
            sequence: 3,
        };
        drafts.evict_expired();
        assert!(!drafts.entries.contains_key(&ChatId(1)));
        assert!(drafts.entries.contains_key(&ChatId(2)));
        assert!(drafts.entries.contains_key(&ChatId(3)));
    }

    #[test]
    fn late_job_cannot_modify_replacement_draft() {
        let chat = ChatId(1);
        let app = App {
            drafts: Mutex::new(Drafts {
                entries: HashMap::from([(
                    chat,
                    Draft {
                        sequence: 2,
                        touched: Instant::now(),
                        session: Session::new(),
                        generating: true,
                    },
                )]),
                sequence: 2,
            }),
            jobs: TaskTracker::new(),
            docx_slots: tokio::sync::Semaphore::new(4),
            uno: None,
        };

        assert!(!app.finish(chat, 1, true, true));
        assert!(app.current(chat, 2));
        assert!(app.finish(chat, 2, false, true));
        {
            let drafts = app.drafts.lock().unwrap();
            let draft = &drafts.entries[&chat];
            assert!(draft.session.word_sent);
            assert!(!draft.generating);
        }
        assert!(app.finish(chat, 2, true, true));
        assert!(!app.current(chat, 2));
    }
}
