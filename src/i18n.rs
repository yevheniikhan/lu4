//! Двомовний інтерфейс (українська / English).
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Uk,
    En,
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set_lang(l: Lang) {
    LANG.store(if l == Lang::En { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 { Lang::En } else { Lang::Uk }
}

pub fn lang_from_code(code: &str) -> Lang {
    if code == "en" { Lang::En } else { Lang::Uk }
}

/// (ключ, українська, English)
const STRINGS: &[(&str, &str, &str)] = &[
    // ---- загальне
    ("app.ready", "Готово. Виберіть джерело звуку й натисніть «Старт».", "Ready. Choose an audio source and press Start."),
    ("btn.start", "Старт", "Start"),
    ("btn.stop", "Стоп", "Stop"),
    ("btn.stopping", "Зупинка…", "Stopping…"),
    ("btn.save", "Зберегти", "Save"),
    ("btn.choose", "Вибрати…", "Choose…"),
    ("btn.test_tone", "Тестовий сигнал", "Test tone"),
    ("btn.refresh_devices", "Оновити пристрої", "Refresh devices"),
    ("btn.open", "Відкрити", "Open"),
    ("btn.copy", "Копіювати", "Copy"),
    ("tog.pause", "Пауза", "Pause"),
    ("tog.voice", "Голос", "Voice"),
    ("tog.subtitles", "Субтитри", "Subtitles"),
    ("tog.panel", "Панель", "Panel"),
    ("theme.dark", "Світла / темна тема", "Light / dark theme"),
    ("ui.language", "Мова інтерфейсу", "Interface language"),
    ("saved", "Налаштування збережено.", "Settings saved."),
    // ---- навігація
    ("nav.translate", "Переклад", "Translate"),
    ("nav.connection", "Підключення", "Connection"),
    ("nav.audio", "Аудіо", "Audio"),
    ("nav.subtitles", "Субтитри", "Subtitles"),
    ("nav.sessions", "Сесії й ціни", "Sessions & prices"),
    ("nav.dialogue", "Діалог", "Dialogue"),
    ("nav.log", "Журнал", "Log"),
    // ---- метрики
    ("m.session", "Сесія", "Session"),
    ("m.connection", "З'єднання", "Connection"),
    ("m.rotation", "До ротації", "Next rotation"),
    ("m.reconnects", "Перепідключень", "Reconnects"),
    ("m.in_buffer", "Буфер входу", "Input buffer"),
    ("m.voice_queue", "Черга голосу", "Voice queue"),
    ("m.session_cost", "Сесія ≈", "Session ≈"),
    ("m.dialogue_cost", "Діалог ≈", "Dialogue ≈"),
    ("m.input", "Вхід", "Input"),
    ("m.output", "Вихід", "Output"),
    ("col.original", "Оригінал", "Original"),
    ("col.translation", "Переклад", "Translation"),
    // ---- діалог
    ("dlg.new", "Новий діалог", "New dialogue"),
    ("dlg.save_as", "Зберегти як…", "Save as…"),
    ("dlg.open_html", "Відкрити HTML", "Open HTML"),
    ("dlg.folder", "Тека діалогу", "Dialogue folder"),
    ("dlg.clear", "Очистити екран", "Clear screen"),
    ("dlg.not_started", "Діалог почнеться з першим запуском", "The dialogue starts with the first run"),
    ("dlg.info", "Діалог: {0} · сесій {1} · рядків перекладу {2} · зберігається автоматично",
     "Dialogue: {0} · sessions {1} · translated lines {2} · saved automatically"),
    ("dlg.empty", "У діалозі ще немає тексту.", "The dialogue has no text yet."),
    ("dlg.stop_first", "Зупиніть переклад, щоб почати новий діалог.", "Stop translation to start a new dialogue."),
    ("dlg.new_done", "Новий діалог: файли створяться з першим запуском.", "New dialogue: files will be created on the first run."),
    ("dlg.saved_to", "Діалог збережено: {0}", "Dialogue saved: {0}"),
    ("dlg.folder_label", "Тека для діалогів", "Dialogues folder"),
    ("dlg.desc", "Увесь діалог (обидва напрямки, усі перезапуски й ротації) зберігається наживо в теці «Dialogue_дата_час»: dialogue.txt і dialogue.jsonl. Після кожної сесії автоматично створюються вибрані формати.",
     "The whole dialogue (both directions, all restarts and rotations) is saved live into a “Dialogue_date_time” folder: dialogue.txt and dialogue.jsonl. Selected formats are generated after every session."),
    ("dlg.auto_formats", "Створювати автоматично", "Generate automatically"),
    ("dlg.fmt_html", "HTML (таблиця оригінал ↔ переклад)", "HTML (original ↔ translation table)"),
    ("dlg.rec", "Аудіозаписи", "Audio recordings"),
    ("dlg.rec_out", "Записувати голос перекладу (WAV)", "Record translated voice (WAV)"),
    ("dlg.rec_in", "Записувати вхідний звук (WAV), лише за згоди учасників", "Record input audio (WAV), only with participants' consent"),
    ("exp.title", "Діалог від {0}", "Dialogue of {0}"),
    ("exp.time", "Час", "Time"),
    ("exp.meta", "Сесій: {0} · Оцінка вартості: USD {1} · Синій: прямий переклад, помаранчевий: зворотний",
     "Sessions: {0} · Estimated cost: USD {1} · Blue: forward, orange: reverse"),
    ("exp.session", "Сесія {0}: {1} → {2}", "Session {0}: {1} → {2}"),
    ("exp.session_end", "Кінець сесії {0}: {1} хв, перепідключень {2}, ≈ USD {3} (разом USD {4})",
     "End of session {0}: {1} min, reconnects {2}, ≈ USD {3} (total USD {4})"),
    // ---- підключення
    ("conn.method", "Спосіб підключення", "Connection method"),
    ("conn.gemini_key", "Gemini API (ключ AI Studio)", "Gemini API (AI Studio key)"),
    ("conn.vertex_adc", "Google Cloud Agent Platform (Vertex AI): вхід через gcloud", "Google Cloud Agent Platform (Vertex AI): gcloud sign-in"),
    ("conn.vertex_sa", "Google Cloud Agent Platform: JSON сервісного акаунта", "Google Cloud Agent Platform: service account JSON"),
    ("conn.vertex_express", "Google Cloud Agent Platform: express-ключ", "Google Cloud Agent Platform: express key"),
    ("conn.api_key", "API-ключ", "API key"),
    ("conn.get_key", "Отримати ключ", "Get a key"),
    ("conn.billing_hint", "Потрібен ключ з увімкненим billing: на безкоштовному рівні дані можуть іти на навчання моделей.",
     "Use a key with billing enabled: on the free tier data may be used to train models."),
    ("conn.project", "Project ID", "Project ID"),
    ("conn.project_hint", "порожньо = з gcloud / JSON", "empty = from gcloud / JSON"),
    ("conn.location", "Регіон", "Location"),
    ("conn.location_hint", "модель доступна лише в global", "the model is available only in global"),
    ("conn.sa_file", "JSON сервісного акаунта", "Service account JSON"),
    ("conn.express_key", "Express-ключ", "Express key"),
    ("conn.gcloud_login", "Увійти через gcloud", "Sign in with gcloud"),
    ("conn.install_gcloud", "Встановити Google Cloud CLI", "Install Google Cloud CLI"),
    ("conn.enable_api", "Увімкнути Agent Platform API", "Enable Agent Platform API"),
    ("conn.billing", "Білінг і кредити", "Billing and credits"),
    ("conn.iam", "Ролі IAM", "IAM roles"),
    ("conn.vertex_hint", "Потрібно: проєкт з білінгом (кредити списуються автоматично), увімкнений Agent Platform API (aiplatform.googleapis.com) і роль Agent Platform User (roles/aiplatform.user).",
     "Required: a project with billing (credits apply automatically), the Agent Platform API (aiplatform.googleapis.com) enabled and the Agent Platform User role (roles/aiplatform.user)."),
    ("conn.model", "Модель", "Model"),
    ("conn.api_version", "Версія API", "API version"),
    ("conn.api_version_hint", "порожньо = автоматично", "empty = automatic"),
    ("conn.src_lang", "Мова мовця", "Speaker language"),
    ("conn.tgt_lang", "Мова перекладу", "Translation language"),
    ("conn.echo", "Повторювати мовлення, що вже мовою перекладу", "Repeat speech already in the target language"),
    ("conn.test", "Перевірити з'єднання", "Test connection"),
    ("conn.testing", "Перевіряю з'єднання…", "Testing connection…"),
    ("conn.test_ok", "З'єднання з {0} успішне.", "Connection to {0} succeeded."),
    ("conn.test_fail", "Перевірка не пройшла: {0} (деталі: «Журнал» → «Звіт для Claude»)", "Test failed: {0} (details: Log → Report for Claude)"),
    ("conn.no_gcloud", "Google Cloud CLI (gcloud) не знайдено. Відкриваю сторінку встановлення.", "Google Cloud CLI (gcloud) not found. Opening the install page."),
    ("conn.gcloud_started", "Відкрито вхід Google у браузері. Після входу натисніть «Перевірити з'єднання».", "Google sign-in opened in your browser. Then press Test connection."),
    ("conn.need_key", "Введіть ключ на сторінці «Підключення».", "Enter the key on the Connection page."),
    // ---- аудіо
    ("aud.source", "Джерело (мова мовця)", "Source (speaker)"),
    ("aud.device", "Пристрій запису (мікрофон, CABLE Output тощо)", "Recording device (microphone, CABLE Output etc.)"),
    ("aud.loopback", "Записується все, що грає на вибраному виході (WASAPI loopback).", "Captures everything playing on the selected output (WASAPI loopback)."),
    ("aud.file", "Аудіофайл (тест без зустрічі)", "Audio file (test without a meeting)"),
    ("aud.file_loop", "Повторювати файл", "Loop the file"),
    ("aud.file_hear", "Чути оригінал файлу", "Hear the original"),
    ("aud.volume", "Гучність", "Volume"),
    ("aud.channel", "Канал", "Channel"),
    ("aud.gain", "Підсилення", "Gain"),
    ("aud.voice", "Голос перекладу", "Translated voice"),
    ("aud.main_out", "Основний вихід", "Main output"),
    ("aud.monitor", "Монітор (навушники)", "Monitor (headphones)"),
    ("aud.backlog", "Макс. відставання", "Max voice lag"),
    ("aud.reverse", "Зворотний переклад (F8)", "Reverse translation (F8)"),
    ("aud.rev_src", "Джерело (мікрофон)", "Source (microphone)"),
    ("aud.rev_hint", "«Як у прямому напрямку» = ті самі пристрої. Для власного мовлення в зустріч: джерело = гарнітура, голос = «CABLE Input», а в Zoom/Meet/Webex мікрофон = «CABLE Output».",
     "“Same as forward” = the same devices. To speak into a meeting: source = headset, voice = “CABLE Input”, and in Zoom/Meet/Webex the microphone = “CABLE Output”."),
    ("aud.economy", "Економія та буферизація", "Saving and buffering"),
    ("aud.gate", "Не надсилати тишу (економить токени)", "Do not send silence (saves tokens)"),
    ("aud.gate_db", "Поріг", "Threshold"),
    ("aud.gate_hang", "Утримання", "Hold"),
    ("aud.in_buffer", "Буфер перепідключення", "Reconnect buffer"),
    ("aud.same", "(як у прямому напрямку)", "(same as forward)"),
    ("aud.default", "(системний за замовчуванням)", "(system default)"),
    ("aud.none", "(вимкнено)", "(off)"),
    ("aud.vbcable_hint", "Для зустрічей потрібен безкоштовний VB-Audio Virtual Cable.", "Meetings need the free VB-Audio Virtual Cable."),
    ("aud.tone_ok", "Тестовий сигнал відтворено: {0}", "Test tone played: {0}"),
    // ---- субтитри
    ("sub.style", "Готовий стиль", "Preset style"),
    ("sub.test", "Тестовий текст", "Sample text"),
    ("sub.clear", "Очистити", "Clear"),
    ("sub.text", "Текст", "Text"),
    ("sub.font", "Шрифт", "Font"),
    ("sub.size", "Розмір", "Size"),
    ("sub.bold", "Жирний", "Bold"),
    ("sub.colour", "Колір тексту", "Text colour"),
    ("sub.align", "Вирівнювання", "Alignment"),
    ("sub.left", "ліворуч", "left"),
    ("sub.center", "по центру", "centre"),
    ("sub.right", "праворуч", "right"),
    ("sub.lines", "Рядків на екрані", "Lines on screen"),
    ("sub.spacing", "Міжрядковий інтервал", "Line spacing"),
    ("sub.partial", "Показувати незавершену фразу", "Show the unfinished phrase"),
    ("sub.partial_dim", "приглушеним кольором", "dimmed"),
    ("sub.effects", "Обведення, тінь і тло", "Outline, shadow and background"),
    ("sub.outline", "Обведення", "Outline"),
    ("sub.outline_colour", "Колір обведення", "Outline colour"),
    ("sub.shadow", "Тінь під текстом", "Text shadow"),
    ("sub.bg", "Колір тла", "Background colour"),
    ("sub.bg_alpha", "Непрозорість тла", "Background opacity"),
    ("sub.text_alpha", "Непрозорість тексту", "Text opacity"),
    ("sub.padding", "Відступ", "Padding"),
    ("sub.corner", "Заокруглення кутів", "Corner radius"),
    ("sub.source", "Оригінал у субтитрах", "Original in subtitles"),
    ("sub.show_source", "Показувати оригінал", "Show the original"),
    ("sub.above", "над перекладом", "above translation"),
    ("sub.below", "під перекладом", "below translation"),
    ("sub.source_colour", "Колір оригіналу", "Original colour"),
    ("sub.source_scale", "Розмір оригіналу", "Original size"),
    ("sub.window", "Вікно і поведінка", "Window and behaviour"),
    ("sub.width", "Ширина", "Width"),
    ("sub.position", "Позиція", "Position"),
    ("sub.bottom", "Внизу", "Bottom"),
    ("sub.top", "Вгорі", "Top"),
    ("sub.middle", "По центру", "Middle"),
    ("sub.clear_after", "Ховати після тиші", "Hide after silence"),
    ("sub.click_through", "Клацання крізь субтитри (вимикати тут)", "Click-through subtitles (turn off here)"),
    ("sub.line_timeout", "Тайм-аут рядка", "Line timeout"),
    ("sub.mouse_hint", "Мишею: перетягування, колесо = розмір шрифту, подвійне клацання = оригінал, ПКМ = меню.",
     "Mouse: drag to move, wheel = font size, double-click = original, right-click = menu."),
    ("sub.panel", "Плаваюча панель", "Floating panel"),
    ("sub.panel_show", "Показувати панель поверх усіх вікон", "Show the panel on top of all windows"),
    ("sub.panel_rot", "Час до ротації з'єднання", "Time to connection rotation"),
    ("sub.panel_cost", "Витрати API (діалог)", "API cost (dialogue)"),
    ("sub.panel_time", "Тривалість сесії", "Session duration"),
    ("sub.bigger", "Більший шрифт", "Larger font"),
    ("sub.smaller", "Менший шрифт", "Smaller font"),
    ("sub.wider", "Ширше", "Wider"),
    ("sub.narrower", "Вужче", "Narrower"),
    ("sub.toggle_source", "Показати/сховати оригінал", "Show/hide original"),
    ("sub.hide", "Сховати", "Hide"),
    ("sub.sample_src", "This is how the original will look in your subtitles.", "This is how the original will look in your subtitles."),
    ("sub.sample_tgt", "Так виглядатиме переклад у субтитрах під час зустрічі.", "Так виглядатиме переклад у субтитрах під час зустрічі."),
    ("sub.sample_partial", "Друга фраза ще формується…", "Друга фраза ще формується…"),
    // ---- сесії
    ("ses.long", "Тривалі сесії (ліміт одного з'єднання ~10 хв)", "Long sessions (one connection lasts ~10 min)"),
    ("ses.overlap", "Нове з'єднання відкривається до закриття старого: переклад без пауз. Рекомендовано.", "A new connection opens before the old one closes: no gaps. Recommended."),
    ("ses.resume", "Відновлення сесії через handle: зберігає контекст, можлива пауза 1–2 с при перемиканні.", "Session resumption handle: keeps context, a 1–2 s pause is possible on switch."),
    ("ses.compression", "Стиснення контексту (sliding window)", "Context compression (sliding window)"),
    ("ses.soft", "М'яка ротація", "Soft rotation"),
    ("ses.hard", "Жорстка ротація", "Hard rotation"),
    ("ses.drain", "Дослухати старе", "Drain old connection"),
    ("ses.silence", "Поріг тиші", "Silence threshold"),
    ("ses.prices", "Ціни для оцінки вартості (USD, перевіряйте актуальні)", "Prices for cost estimate (USD, check current ones)"),
    ("ses.tps", "Аудіотокенів за секунду", "Audio tokens per second"),
    ("ses.price_in", "Вхід за 1M токенів", "Input per 1M tokens"),
    ("ses.price_out", "Вихід за 1M токенів", "Output per 1M tokens"),
    // ---- журнал
    ("log.report", "Звіт для Claude (копіює в буфер)", "Report for Claude (copies to clipboard)"),
    ("log.open_folder", "Тека логів", "Logs folder"),
    ("log.copy", "Копіювати журнал", "Copy log"),
    ("log.diag", "Діагностика", "Diagnostics"),
    ("log.verbose", "Детальний лог", "Verbose log"),
    ("log.report_done", "Звіт збережено й скопійовано в буфер: {0}", "Report saved and copied to clipboard: {0}"),
    ("log.copied", "Журнал скопійовано.", "Log copied."),
    // ---- статуси контролера/рушія
    ("st.starting", "Запуск {0} → {1}…", "Starting {0} → {1}…"),
    ("st.switching", "Перемикаю напрямок на {0} → {1}…", "Switching direction to {0} → {1}…"),
    ("st.direction", "Напрямок: {0} → {1}", "Direction: {0} → {1}"),
    ("st.connecting", "Підключення до {0}…", "Connecting to {0}…"),
    ("st.connected", "Підключено: з'єднання #{0} ({1})", "Connected: connection #{0} ({1})"),
    ("st.lost", "З'єднання втрачено, перепідключаюсь… (буфер {0} с)", "Connection lost, reconnecting… (buffer {0} s)"),
    ("st.retry", "Не вдалося підключитися ({0}). Повтор через {1} с…", "Could not connect ({0}). Retrying in {1} s…"),
    ("st.no_compression", "Сервер не прийняв стиснення контексту: вимикаю його.", "The server rejected context compression: disabling it."),
    ("st.no_resume", "Сервер не прийняв session resumption: перемикаюсь на overlap.", "The server rejected session resumption: switching to overlap."),
    ("st.http404", "HTTP 404: сервер не знайшов endpoint або модель. Деталі: «Журнал» → «Звіт для Claude».", "HTTP 404: endpoint or model not found. Details: Log → Report for Claude."),
    ("st.stopped", "Зупинено. Сесія {0} хв, перепідключень {1}, ≈ USD {2}.", "Stopped. Session {0} min, reconnects {1}, ≈ USD {2}."),
    ("st.fatal", "Зупинено: {0}", "Stopped: {0}"),
    ("st.start_failed", "Не вдалося запустити: {0}", "Could not start: {0}"),
    ("st.paused", "Пауза: звук не надсилається й не оплачується.", "Paused: audio is not sent or billed."),
    ("st.resumed", "Продовжено.", "Resumed."),
    ("st.no_input", "Вхідний пристрій не дає жодного звуку ({0}). Перевірте джерело на сторінці «Аудіо» та дозволи мікрофона Windows.",
     "The input device delivers no audio ({0}). Check the source on the Audio page and Windows microphone permissions."),
    ("st.silence", "На вході тиша вже {0} с ({1}, {2} дБ). Перевірте, що звук іде саме на цей пристрій.",
     "Input has been silent for {0} s ({1}, {2} dB). Check that audio goes to this device."),
    ("st.input_ok", "Звук на вході є.", "Input audio detected."),
    ("st.file_done", "Файл відтворено до кінця.", "The file has finished playing."),
    ("st.voice_drop", "Голос відстав: пропущено {0} с, щоб наздогнати мовця.", "Voice lagged: skipped {0} s to catch up with the speaker."),
    ("st.rotation", "Ротація з'єднання #{0}: {1}.", "Rotating connection #{0}: {1}."),
    ("rot.lost", "з'єднання розірвано", "connection dropped"),
    ("rot.goaway", "сервер попередив про розрив (GoAway)", "server announced disconnect (GoAway)"),
    ("rot.hard", "жорсткий ліміт", "hard limit"),
    ("rot.soft", "планова ротація в паузі", "planned rotation during a pause"),
    ("st.closed", "З'єднання #{0} закрито (прожило {1} хв).", "Connection #{0} closed (lived {1} min)."),
    ("err.no_key", "Не задано ключ API (сторінка «Підключення»).", "No API key set (Connection page)."),
    ("err.no_project", "Вкажіть Project ID Google Cloud (сторінка «Підключення»).", "Enter the Google Cloud Project ID (Connection page)."),
    ("err.no_adc", "Немає облікових даних gcloud. Встановіть Google Cloud CLI і натисніть «Увійти через gcloud».", "No gcloud credentials. Install Google Cloud CLI and press Sign in with gcloud."),
    ("err.no_sa", "Не знайдено JSON-файл сервісного акаунта.", "Service account JSON file not found."),
    ("err.no_file", "Не вибрано аудіофайл.", "No audio file selected."),
    ("err.no_loopback", "Не вибрано пристрій для системного звуку.", "No device selected for system sound."),
    ("dir.fwd", "прямий", "forward"),
    ("dir.rev", "зворотний", "reverse"),
    ("tr.title", "Транскрипт", "Transcript"),
    ("tr.live", "НАЖИВО", "LIVE"),
    ("tr.empty", "Текст з'явиться тут після запуску (F9)", "Text will appear here once you start (F9)"),
    ("insp.close", "Сховати панель налаштувань", "Hide settings panel"),
    ("aud.kind", "Тип джерела", "Source type"),
    ("aud.k_device", "Пристрій", "Device"),
    ("aud.k_loopback", "Системний звук", "System sound"),
    ("aud.k_file", "Файл", "File"),
    ("aud.output_dev", "Вихід для запису", "Output to capture"),
    ("aud.input_dev", "Пристрій запису", "Recording device"),
    ("aud.file_path", "Аудіофайл", "Audio file"),
    ("ses.strategy", "Стратегія", "Strategy"),
    ("ses.per_hour", "Оцінка вартості безперервного перекладу: USD {0} за годину.", "Estimated cost of continuous translation: USD {0} per hour."),
    ("dlg.actions", "Дії", "Actions"),
    ("m.dialogue_cost_hint", "Оцінка вартості всього діалогу за тарифами з налаштувань сесії", "Estimated cost of the whole dialogue at the rates set in Session settings"),
    ("m.rotation_hint", "Час до планової заміни з'єднання (ліміт сесії Gemini Live)", "Time until the planned connection swap (Gemini Live session limit)"),
    ("ui.lang", "Мова інтерфейсу", "Interface language"),
    ("vmic.title", "Віртуальний мікрофон", "Virtual microphone"),
    ("vmic.enable", "Передавати голос перекладу в мікрофон для Zoom / Meet / Webex", "Send the translated voice to a microphone for Zoom / Meet / Webex"),
    ("vmic.device", "Віртуальний кабель", "Virtual cable"),
    ("vmic.auto_label", "(знайти автоматично)", "(detect automatically)"),
    ("vmic.auto", "Авто: {0}", "Auto: {0}"),
    ("vmic.auto_none", "Авто: кабель не знайдено", "Auto: no cable found"),
    ("vmic.hint", "У програмі зустрічі виберіть мікрофон «{0}».", "In the meeting app choose the microphone \"{0}\"."),
    ("vmic.install_hint", "Windows не дає програмам писати прямо в мікрофон, тому потрібен безкоштовний віртуальний кабель VB-Audio Cable. Встановіть його й перезавантажте комп'ютер.", "Windows does not let apps write into a microphone directly, so a free virtual cable (VB-Audio Cable) is needed. Install it and restart the computer."),
    ("vmic.route", "Переклад у мікрофон", "Translation to microphone"),
    ("vmic.route_reverse", "Лише зворотний", "Reverse only"),
    ("vmic.route_both", "Обидва напрямки", "Both directions"),
    ("vmic.volume", "Гучність перекладу", "Translation volume"),
    ("vmic.own", "Передавати і мій живий голос (з мікрофона)", "Also send my live voice (from the microphone)"),
    ("vmic.own_device", "Мій мікрофон", "My microphone"),
    ("vmic.own_volume", "Гучність мого голосу", "My voice volume"),
    ("vmic.own_reverse", "Мій голос під перекладом", "My voice under translation"),
    ("vmic.duck", "Приглушувати мій голос, поки звучить переклад", "Duck my voice while the translation plays"),
    ("vmic.note", "Працює, поки STRILA запущено. Під час паузи співрозмовники чують ваш голос повністю. Якщо STRILA зупинено, у Zoom поверніть звичайний мікрофон.", "Works while STRILA is running. During a pause participants hear your voice in full. When STRILA is stopped, switch Zoom back to your normal microphone."),
    ("vmic.no_cable", "Віртуальний мікрофон: кабель не знайдено (Аудіо → Віртуальний мікрофон)", "Virtual microphone: no cable found (Audio → Virtual microphone)"),
    ("vmic.active", "Віртуальний мікрофон активний: у зустрічі виберіть «{0}»", "Virtual microphone active: choose \"{0}\" in the meeting"),
    // ---- панель
    ("panel.rot_menu", "Показувати час до ротації", "Show time to rotation"),
    ("panel.cost_menu", "Показувати витрати API", "Show API cost"),
    ("panel.time_menu", "Показувати тривалість", "Show duration"),
    ("panel.open_main", "Головне вікно", "Main window"),
    ("panel.handle_hint", "Перетягніть, щоб перемістити · подвійне клацання: головне вікно · ПКМ: меню", "Drag to move · double-click: main window · right-click: menu"),
];

fn table() -> &'static HashMap<&'static str, (&'static str, &'static str)> {
    static T: OnceLock<HashMap<&'static str, (&'static str, &'static str)>> = OnceLock::new();
    T.get_or_init(|| STRINGS.iter().map(|(k, u, e)| (*k, (*u, *e))).collect())
}

/// Переклад рядка за ключем для поточної мови інтерфейсу.
pub fn t(key: &str) -> &'static str {
    match table().get(key) {
        Some((u, e)) => if lang() == Lang::En { e } else { u },
        None => "???",
    }
}

/// Переклад з підстановкою {0}, {1}, …
pub fn tf(key: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut s = t(key).to_string();
    for (i, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), &a.to_string());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_keys_unique_and_formatted() {
        let mut seen = std::collections::HashSet::new();
        for (k, _, _) in STRINGS {
            assert!(seen.insert(*k), "duplicate key {k}");
        }
        set_lang(Lang::En);
        assert_eq!(tf("st.connected", &[&3, &"model"]), "Connected: connection #3 (model)");
        set_lang(Lang::Uk);
        assert!(t("btn.start").starts_with("Старт"));
    }
}
