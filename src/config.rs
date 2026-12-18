//! Налаштування: %APPDATA%\STRILA\settings.json (з міграцією з Uluelu та старої Python-версії LiveTranslatorUA).
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const APP_NAME: &str = "STRILA";
/// Повна назва, яку розшифровує акронім.
pub const APP_FULL_NAME: &str = "Smart Translation";
/// Версія для показу: «0.1.2 beta».
pub fn version_label() -> String {
    let v = APP_VERSION;
    let core = v.split('-').next().unwrap_or(v);
    if v.contains("beta") { format!("{core} beta") } else { core.to_string() }
}
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Короткий хеш коміту збірки (задається в GitHub Actions через GITHUB_SHA), щоб розрізняти збірки.
pub fn build_id() -> &'static str {
    match option_env!("GITHUB_SHA") {
        Some(sha) if sha.len() >= 7 => &sha[..7],
        _ => "local",
    }
}

/// Спеціальні значення пристроїв (зберігаються в налаштуваннях; показуються локалізовано).
pub const DEV_DEFAULT: &str = "";
pub const DEV_NONE: &str = "-";
pub const DEV_SAME: &str = "=";

pub const BACKEND_GEMINI_KEY: &str = "gemini_key";
pub const BACKEND_VERTEX_ADC: &str = "vertex_adc";
pub const BACKEND_VERTEX_SA: &str = "vertex_sa";
pub const BACKEND_VERTEX_EXPRESS: &str = "vertex_express";

/// Модель за замовчуванням і попередня (для міграції збережених налаштувань).
pub const DEFAULT_MODEL: &str = "gemini-4-live-translate";
pub const LEGACY_MODEL: &str = "gemini-3.5-live-translate-preview";
/// Поточна ревізія формату налаштувань (для одноразових міграцій).
pub const CONFIG_REV: u32 = 1;
/// Межа розміру інструкцій із глосарієм (символи). Документація ліміту не називає, але інструкція
/// займає частину контексту сесії (16K токенів у gemini-4-live-translate), тож тримаємо її стислою.
pub const INSTRUCTION_MAX_CHARS: usize = 12_000;

pub fn app_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let p = base.join(APP_NAME);
    let _ = std::fs::create_dir_all(&p);
    p
}

/// Тека даних (інструменти ffmpeg і yt-dlp): %LOCALAPPDATA%\STRILA.
pub fn data_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_NAME)
}

pub fn default_output_dir() -> PathBuf {
    dirs::document_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_NAME)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // інтерфейс
    pub ui_lang: String,
    pub dark_theme: bool,
    // підключення
    pub backend: String,
    pub vertex_project: String,
    pub vertex_location: String,
    pub vertex_sa_file: String,
    pub model: String,
    pub api_version: String,
    // мови
    pub source_lang: String,
    pub target_lang: String,
    pub echo_target: bool,
    /// оригінал розпізнає окремий розпізнавач із заданою мовою входу (модель перекладу плутає схожі мови)
    pub src_asr: bool,
    // інструкції перекладу (systemInstruction; лише на старті сесії)
    pub instructions_enabled: bool,
    /// Інструкції прямого напрямку (source_lang → target_lang).
    pub instructions_text: String,
    /// Інструкції зворотного напрямку (target_lang → source_lang).
    pub instructions_text_rev: String,
    /// Глосарій: ліва колонка мовою source_lang.
    pub glossary_text: String,
    /// Файл глосарія або профілю з розділами [instructions xx>yy] і [glossary xx-yy].
    pub glossary_file: String,
    /// Готовий голос (speechConfig); порожньо = відтворення голосу мовця.
    pub voice_name: String,
    /// голос зворотного напрямку: «=» як у прямому, порожньо голос мовця, інакше назва готового голосу
    pub voice_name_rev: String,
    #[serde(default = "rev_zero")]
    pub config_rev: u32,
    // транскрибування файлів і посилань
    pub trn_source: String,
    pub trn_file: String,
    pub trn_url: String,
    pub trn_language: String,
    pub trn_diarization: bool,
    pub trn_timestamps: bool,
    pub trn_smart: bool,
    pub trn_use_glossary: bool,
    pub trn_proofread: bool,
    pub trn_search: bool,
    pub trn_context: String,
    pub trn_summary_short: bool,
    pub trn_summary_detailed: bool,
    pub trn_summary_lang: String,
    pub trn_text_model: String,
    pub trn_thinking: String,
    pub trn_pdf_engine: String,
    pub trn_keep_audio: bool,
    pub trn_glossary_file: String,
    pub trn_gloss_topic: String,
    pub trn_translate: bool,
    pub trn_dub: bool,
    pub trn_target_lang: String,
    pub trn_review: bool,
    pub trn_tts_model: String,
    pub trn_tts_voice: String,
    pub trn_speaker_voices: String,
    pub trn_tts_style: String,
    pub trn_max_speed: f32,
    pub trn_bg_volume: f32,
    pub trn_bg_separate: bool,
    /// розпізнавання: «gemini» або «whisper» (локально)
    pub trn_engine: String,
    pub trn_whisper_model: String,
    // запис нарад без перекладу
    /// звідки брати співрозмовників: «system» (звук ПК, крім STRILA), «loopback» або «device»
    pub meet_source: String,
    pub meet_device: String,
    pub meet_mic: String,
    /// після зупинки одразу транскрибувати й підсумувати
    pub meet_auto: bool,
    /// живе розпізнавання під час запису: «gemini» (Gemini Transcribe Live), «whisper» або «off»
    pub meet_live: String,
    /// після зупинки перерозпізнати весь запис (точніше, з розділенням мовців), а не брати живий транскрипт
    pub meet_retranscribe: bool,
    /// «Лише субтитри»: рушій «gemini» або «whisper»; кого показувати: «others», «me», «both»
    pub cap_engine: String,
    pub cap_source: String,
    /// мова субтитрів («auto» або код), друга мова для двомовних заходів («» немає)
    pub cap_lang: String,
    pub cap_lang2: String,
    /// «Написати й озвучити»: куди звучить, переклад, голос, швидкі фрази
    pub spk_vmic: bool,
    pub spk_headphones: bool,
    pub spk_translate: bool,
    pub spk_lang: String,
    pub spk_voice: String,
    pub spk_style: String,
    pub spk_volume: f32,
    /// плаваючий віджет «Написати й озвучити» (завжди поверх)
    pub spk_floating: bool,
    pub spk_float_x: f32,
    pub spk_float_y: f32,
    pub spk_quick: Vec<String>,
    pub trn_keep_original: bool,
    // переклад відео: пресет і рушії
    /// «local», «economy», «standard», «premium» (останній застосований пресет)
    pub trn_preset: String,
    /// термінологічний глосарій з транскрипту перед перекладом
    pub trn_auto_glossary: bool,
    pub trn_gloss_model: String,
    pub trn_gloss_search: bool,
    /// зупинитися після глосарія, щоб перевірити й виправити його
    pub trn_gloss_pause: bool,
    /// переклад: «gemini» або «local» (OpenAI-сумісний сервер: Ollama, llama.cpp)
    pub trn_translate_engine: String,
    /// озвучка: «gemini» або «local» (OpenAI-сумісний /v1/audio/speech)
    pub trn_tts_engine: String,
    /// голоси Gemini, створені за описом голосів мовців оригіналу
    pub trn_voice_design: bool,
    pub local_llm_url: String,
    pub local_llm_model: String,
    pub local_tts_url: String,
    pub local_tts_model: String,
    pub local_tts_voice: String,
    /// межа вартості перекладу відео (USD), понад яку завдання чекає на підтвердження; 0 = не питати
    pub trn_cost_limit: f32,
    /// автоматичний режим перекладу відео: без зупинок; глосарій перевіряє модель, межа витрат зупиняє завдання
    pub trn_auto_mode: bool,
    /// моделі етапів перекладу відео (переклад окремо від підсумків, які беруть trn_text_model)
    pub trn_asr_model: String,
    pub trn_proof_model: String,
    pub trn_translate_model: String,
    pub trn_voice_model: String,
    /// раз на добу оновлювати каталог моделей з репозиторію STRILA і перелік моделей Gemini API
    pub models_auto_refresh: bool,
    /// продовжувати незавершене завдання з того самого джерела в його теці
    pub trn_resume: bool,
    // Gemini Live Duplex: повнодуплексна голосова розмова
    pub dx_model: String,
    pub dx_voice: String,
    pub dx_language: String,
    pub dx_thinking: String,
    /// low або high
    pub dx_backchannel: String,
    pub dx_interruption: String,
    pub dx_search: bool,
    /// assistant, interpreter, custom
    pub dx_role: String,
    pub dx_instruction: String,
    /// додавати інструкції й глосарій профілю перекладу
    pub dx_use_profile: bool,
    pub dx_input: String,
    pub dx_output: String,
    pub dx_volume: f32,
    /// ключ API лише на час роботи програми (не зберігається на диску й у сховищі Windows)
    pub key_session_only: bool,
    // трансляція субтитрів через MQTT
    pub mqtt_enabled: bool,
    pub mqtt_host: String,
    pub mqtt_port: u16,
    pub mqtt_tls: bool,
    pub mqtt_user: String,
    pub mqtt_topic: String,
    pub mqtt_client_id: String,
    pub mqtt_qos: u8,
    pub mqtt_partials: bool,
    /// що йде на перший брокер: «all», «orig», «tr» або код мови
    pub mqtt_filter: String,
    /// другий брокер MQTT (наприклад, окремо для другої мови)
    pub mqtt2_enabled: bool,
    pub mqtt2_host: String,
    pub mqtt2_port: u16,
    pub mqtt2_tls: bool,
    pub mqtt2_user: String,
    pub mqtt2_topic: String,
    pub mqtt2_client_id: String,
    pub mqtt2_filter: String,
    // сесії
    pub session_strategy: String,
    pub use_compression: bool,
    pub compression_trigger_tokens: u64,
    pub rotate_soft_min: f64,
    pub rotate_hard_min: f64,
    pub overlap_drain_s: f64,
    pub silence_db: f32,
    // звук ПК, крім STRILA: приглушення інших програм ("off", "speech" — поки звучить переклад, "always")
    pub sys_duck_mode: String,
    pub sys_duck_level: f32,
    // оригінал через STRILA: DeepFilterNet прибирає голос, фон грає на вихід перекладу
    pub pass_enabled: bool,
    pub pass_voice: f32,
    pub pass_bg: f32,
    // таймер: автозупинка ("after" через N хв або "at" о годині) і автозапуск ("once", "daily", "weekdays")
    pub timer_stop_enabled: bool,
    pub timer_stop_mode: String,
    pub timer_stop_after_min: u32,
    pub timer_stop_at: String,
    pub timer_start_enabled: bool,
    pub timer_start_at: String,
    pub timer_start_repeat: String,
    // аудіо
    pub input_kind: String,
    pub input_device: String,
    pub loopback_device: String,
    pub input_file: String,
    pub file_loop: bool,
    pub file_play_source: bool,
    pub file_source_volume: f32,
    pub input_channel: String,
    pub input_gain_db: f32,
    pub output_device: String,
    pub output_volume: f32,
    pub monitor_device: String,
    pub monitor_volume: f32,
    pub voice_enabled: bool,
    pub max_voice_backlog_s: f32,
    pub max_input_buffer_s: f32,
    pub gate_enabled: bool,
    pub gate_threshold_db: f32,
    pub gate_hang_ms: u64,
    /// Автоматичне вирівнювання гучності входу (тихий або нерівний голос).
    pub agc_enabled: bool,
    pub agc_target_db: f32,
    pub agc_max_gain_db: f32,
    // зворотний переклад
    pub direction: String,
    pub reverse_input_device: String,
    pub reverse_output_device: String,
    pub reverse_monitor_device: String,
    /// обидва напрямки одночасно: друга, паралельна сесія перекладає моє мовлення протилежною мовою
    pub parallel_reverse: bool,
    // віртуальний мікрофон: голос перекладу йде у віртуальний кабель, який учасники зустрічі чують як мікрофон
    pub vmic_enabled: bool,
    /// вихід віртуального кабелю (наприклад, «CABLE Input»); порожньо = знайти автоматично
    pub vmic_device: String,
    /// "reverse" = лише зворотний переклад (моє мовлення для співрозмовників), "both" = обидва напрямки
    pub vmic_route: String,
    pub vmic_volume: f32,
    /// передавати в кабель і мій живий голос з мікрофона
    pub vmic_own_voice: bool,
    pub vmic_own_device: String,
    pub vmic_own_volume: f32,
    /// частка мого голосу під час зворотного перекладу (0 = лише переклад)
    pub vmic_own_reverse: f32,
    /// приглушувати мій голос, поки звучить переклад
    pub vmic_duck: bool,
    // плаваюча панель
    pub floating_enabled: bool,
    pub floating_show_rotation: bool,
    pub floating_show_cost: bool,
    pub floating_show_elapsed: bool,
    pub floating_x: f32,
    pub floating_y: f32,
    // субтитри
    pub overlay_enabled: bool,
    pub overlay_font: String,
    pub overlay_font_size: f32,
    pub overlay_bold: bool,
    pub overlay_fg: String,
    pub overlay_text_alpha: f32,
    pub overlay_bg: String,
    pub overlay_bg_alpha: f32,
    pub overlay_outline_px: f32,
    pub overlay_outline_fg: String,
    pub overlay_shadow: bool,
    pub overlay_align: String,
    pub overlay_lines: u32,
    pub overlay_width: f32,
    pub overlay_padding: f32,
    pub overlay_corner: f32,
    pub overlay_line_spacing: f32,
    pub overlay_show_partial: bool,
    /// показ субтитрів: «live» (як розпізнається), «blocks» (цілі блоки), «reviewed» (блоки після вичитки)
    pub overlay_mode: String,
    pub cue_chars: u32,
    pub cue_cps: f32,
    /// рецензент субтитрів: модель, пошук Google, найбільше запізнення, тема й терміни
    pub rev_model: String,
    pub rev_search: bool,
    pub rev_delay_s: f32,
    pub rev_hints: String,
    /// свої терміни й автоглосарій як словник розпізнавання (customVocabulary)
    pub cap_vocab: bool,
    pub overlay_partial_dim: bool,
    pub overlay_show_source: bool,
    pub overlay_source_pos: String,
    pub overlay_source_fg: String,
    pub overlay_source_scale: f32,
    pub overlay_clear_after_s: f32,
    pub overlay_x: f32,
    pub overlay_y: f32,
    pub overlay_click_through: bool,
    pub line_timeout_s: f64,
    pub max_line_chars: usize,
    // діалог
    pub output_dir: String,
    pub record_output_wav: bool,
    pub record_input_wav: bool,
    pub export_formats: String,
    // ціни
    pub audio_tokens_per_sec: f64,
    pub price_in_per_m: f64,
    pub price_out_per_m: f64,
    // діагностика / вікно
    pub verbose_log: bool,
    pub window_w: f32,
    pub window_h: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ui_lang: "uk".into(),
            dark_theme: false,
            backend: BACKEND_GEMINI_KEY.into(),
            vertex_project: String::new(),
            vertex_location: "global".into(),
            vertex_sa_file: String::new(),
            model: DEFAULT_MODEL.into(),
            api_version: String::new(),
            source_lang: "en".into(),
            target_lang: "uk".into(),
            echo_target: false,
            src_asr: true,
            instructions_enabled: true,
            instructions_text: String::new(),
            instructions_text_rev: String::new(),
            glossary_text: String::new(),
            glossary_file: String::new(),
            voice_name: String::new(),
            voice_name_rev: "=".into(),
            config_rev: CONFIG_REV,
            trn_source: "file".into(),
            trn_file: String::new(),
            trn_url: String::new(),
            trn_language: "auto".into(),
            trn_diarization: true,
            trn_timestamps: true,
            trn_smart: false,
            trn_use_glossary: true,
            trn_proofread: true,
            trn_search: true,
            trn_context: String::new(),
            trn_summary_short: true,
            trn_summary_detailed: false,
            trn_summary_lang: "uk".into(),
            trn_text_model: "gemini-4-hydrogen".into(),
            trn_thinking: "medium".into(),
            trn_pdf_engine: "auto".into(),
            trn_keep_audio: false,
            trn_glossary_file: String::new(),
            trn_gloss_topic: String::new(),
            trn_translate: false,
            trn_dub: false,
            trn_target_lang: "uk".into(),
            trn_review: true,
            trn_tts_model: "gemini-3.8-flash-tts".into(),
            trn_tts_voice: "Charon".into(),
            trn_speaker_voices: "Charon, Kore, Iapetus, Erinome".into(),
            trn_tts_style: "clear, calm, natural documentary narration".into(),
            trn_max_speed: 1.3,
            trn_bg_volume: 0.12,
            trn_bg_separate: true,
            trn_engine: "gemini".into(),
            trn_whisper_model: crate::whisper::DEFAULT_MODEL.into(),
            meet_source: if cfg!(windows) { "system".into() } else { "loopback".into() },
            meet_device: DEV_DEFAULT.into(),
            meet_mic: DEV_DEFAULT.into(),
            meet_auto: true,
            meet_live: "gemini".into(),
            meet_retranscribe: false,
            cap_engine: "gemini".into(),
            cap_source: "others".into(),
            cap_lang: "uk".into(),
            cap_lang2: String::new(),
            overlay_mode: "live".into(),
            cue_chars: 42,
            cue_cps: 15.0,
            rev_model: "gemini-3.8-flash".into(),
            rev_search: true,
            rev_delay_s: 6.0,
            rev_hints: String::new(),
            cap_vocab: true,
            spk_vmic: true,
            spk_headphones: false,
            spk_translate: false,
            spk_lang: String::new(),
            spk_voice: "Kore".into(),
            spk_style: String::new(),
            spk_volume: 1.0,
            spk_floating: false,
            spk_float_x: -1.0,
            spk_float_y: -1.0,
            spk_quick: vec!["Дякую, я вас чую.".into(), "Хвилинку, будь ласка.".into(), "Чи можете повторити?".into()],
            trn_keep_original: true,
            trn_preset: "standard".into(),
            trn_auto_glossary: true,
            trn_gloss_model: "gemini-4-hydrogen".into(),
            trn_gloss_search: true,
            trn_gloss_pause: false,
            trn_translate_engine: "gemini".into(),
            trn_tts_engine: "gemini".into(),
            trn_voice_design: false,
            local_llm_url: "http://localhost:11434/v1".into(),
            local_llm_model: "translategemma:12b".into(),
            local_tts_url: "http://127.0.0.1:1919/v1".into(),
            local_tts_model: "zonos3".into(),
            local_tts_voice: String::new(),
            trn_cost_limit: 1.0,
            trn_auto_mode: false,
            trn_asr_model: "gemini-transcribe-1".into(),
            trn_proof_model: "gemini-4-hydrogen".into(),
            trn_translate_model: "gemini-4-hydrogen".into(),
            trn_voice_model: "gemini-4-hydrogen".into(),
            models_auto_refresh: true,
            trn_resume: true,
            dx_model: crate::duplex::DEFAULT_MODEL.into(),
            dx_voice: crate::duplex::DEFAULT_VOICE.into(),
            dx_language: "en-US".into(),
            dx_thinking: "medium".into(),
            dx_backchannel: "low".into(),
            dx_interruption: "low".into(),
            dx_search: false,
            dx_role: "assistant".into(),
            dx_instruction: String::new(),
            dx_use_profile: true,
            dx_input: String::new(),
            dx_output: String::new(),
            dx_volume: 1.0,
            key_session_only: false,
            mqtt_enabled: false,
            mqtt_host: String::new(),
            mqtt_port: 1883,
            mqtt_tls: false,
            mqtt_user: String::new(),
            mqtt_topic: "strila/subtitles".into(),
            mqtt_client_id: String::new(),
            mqtt_qos: 0,
            mqtt_partials: false,
            mqtt_filter: "all".into(),
            mqtt2_enabled: false,
            mqtt2_host: String::new(),
            mqtt2_port: 1883,
            mqtt2_tls: false,
            mqtt2_user: String::new(),
            mqtt2_topic: "strila/subtitles2".into(),
            mqtt2_client_id: String::new(),
            mqtt2_filter: "all".into(),
            session_strategy: "overlap".into(),
            use_compression: true,
            compression_trigger_tokens: 0,
            rotate_soft_min: 8.0,
            rotate_hard_min: 9.3,
            overlap_drain_s: 3.0,
            silence_db: -45.0,
            sys_duck_mode: "speech".into(),
            sys_duck_level: 0.2,
            pass_enabled: false,
            pass_voice: 0.0,
            pass_bg: 1.0,
            timer_stop_enabled: false,
            timer_stop_mode: "after".into(),
            timer_stop_after_min: 60,
            timer_stop_at: "18:00".into(),
            timer_start_enabled: false,
            timer_start_at: "09:00".into(),
            timer_start_repeat: "once".into(),
            input_kind: "device".into(),
            input_device: DEV_DEFAULT.into(),
            loopback_device: DEV_DEFAULT.into(),
            input_file: String::new(),
            file_loop: false,
            file_play_source: true,
            file_source_volume: 0.35,
            input_channel: "mix".into(),
            input_gain_db: 0.0,
            output_device: DEV_DEFAULT.into(),
            output_volume: 1.0,
            monitor_device: DEV_NONE.into(),
            monitor_volume: 0.7,
            voice_enabled: true,
            max_voice_backlog_s: 6.0,
            max_input_buffer_s: 30.0,
            gate_enabled: false,
            gate_threshold_db: -50.0,
            gate_hang_ms: 1500,
            agc_enabled: true,
            agc_target_db: -18.0,
            agc_max_gain_db: 18.0,
            direction: "forward".into(),
            reverse_input_device: DEV_SAME.into(),
            reverse_output_device: DEV_SAME.into(),
            reverse_monitor_device: DEV_SAME.into(),
            parallel_reverse: false,
            vmic_enabled: false,
            vmic_device: String::new(),
            vmic_route: "reverse".into(),
            vmic_volume: 1.0,
            vmic_own_voice: true,
            vmic_own_device: DEV_DEFAULT.into(),
            vmic_own_volume: 1.0,
            vmic_own_reverse: 0.0,
            vmic_duck: true,
            floating_enabled: true,
            floating_show_rotation: true,
            floating_show_cost: true,
            floating_show_elapsed: false,
            floating_x: -1.0,
            floating_y: -1.0,
            overlay_enabled: true,
            overlay_font: "Segoe UI".into(),
            overlay_font_size: 30.0,
            overlay_bold: true,
            overlay_fg: "#FFFFFF".into(),
            overlay_text_alpha: 1.0,
            overlay_bg: "#101010".into(),
            overlay_bg_alpha: 0.8,
            overlay_outline_px: 0.0,
            overlay_outline_fg: "#000000".into(),
            overlay_shadow: false,
            overlay_align: "center".into(),
            overlay_lines: 2,
            overlay_width: 1200.0,
            overlay_padding: 16.0,
            overlay_corner: 0.0,
            overlay_line_spacing: 4.0,
            overlay_show_partial: true,
            overlay_partial_dim: true,
            overlay_show_source: false,
            overlay_source_pos: "above".into(),
            overlay_source_fg: "#B0B0B0".into(),
            overlay_source_scale: 0.6,
            overlay_clear_after_s: 0.0,
            overlay_x: -1.0,
            overlay_y: -1.0,
            overlay_click_through: false,
            line_timeout_s: 2.5,
            max_line_chars: 140,
            output_dir: default_output_dir().to_string_lossy().into_owned(),
            record_output_wav: false,
            record_input_wav: false,
            export_formats: "html,md,srt".into(),
            audio_tokens_per_sec: 25.0,
            price_in_per_m: 3.50,
            price_out_per_m: 21.00,
            verbose_log: false,
            window_w: 1240.0,
            window_h: 820.0,
        }
    }
}

fn strip_api_suffix(s: &str) -> String {
    // «Назва [WASAPI]» зі старої версії -> «Назва»
    if let Some(i) = s.rfind(" [") {
        if s.ends_with(']') {
            return s[..i].to_string();
        }
    }
    s.to_string()
}

fn migrate_device(s: &str) -> String {
    match s {
        "(вимкнено)" => DEV_NONE.into(),
        "(системний за замовчуванням)" => DEV_DEFAULT.into(),
        "(як у прямому напрямку)" => DEV_SAME.into(),
        other => strip_api_suffix(other.trim_start_matches("🔁 ")),
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        app_dir().join("settings.json")
    }

    pub fn load() -> Self {
        let p = Self::path();
        if let Ok(txt) = std::fs::read_to_string(&p) {
            if let Ok(s) = serde_json::from_str::<Settings>(&txt) {
                return s.sanitised();
            }
        }
        // міграція з Uluelu (попередня назва Rust-версії)
        let prev = dirs::config_dir().unwrap_or_default().join("Uluelu").join("settings.json");
        if let Ok(txt) = std::fs::read_to_string(&prev) {
            if let Ok(mut s) = serde_json::from_str::<Settings>(&txt) {
                let old_docs = dirs::document_dir().unwrap_or_default().join("Uluelu");
                if std::path::Path::new(&s.output_dir) == old_docs {
                    s.output_dir = default_output_dir().to_string_lossy().into_owned();
                }
                log::info!("Налаштування перенесено з {}", prev.display());
                return s.sanitised();
            }
        }
        // міграція з Python-версії (LiveTranslatorUA)
        let old = dirs::config_dir().unwrap_or_default().join("LiveTranslatorUA").join("settings.json");
        if let Ok(txt) = std::fs::read_to_string(&old) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                if let Ok(mut s) = serde_json::from_value::<Settings>(v.clone()) {
                    for f in [&mut s.input_device, &mut s.output_device, &mut s.monitor_device, &mut s.loopback_device,
                              &mut s.reverse_input_device, &mut s.reverse_output_device, &mut s.reverse_monitor_device] {
                        *f = migrate_device(f);
                    }
                    if s.reverse_input_device.is_empty() { s.reverse_input_device = DEV_SAME.into(); }
                    if s.reverse_output_device.is_empty() { s.reverse_output_device = DEV_SAME.into(); }
                    if s.reverse_monitor_device.is_empty() { s.reverse_monitor_device = DEV_SAME.into(); }
                    let transparent = v.get("overlay_transparent_bg").and_then(|x| x.as_bool()).unwrap_or(false);
                    let alpha = v.get("overlay_alpha").and_then(|x| x.as_f64()).unwrap_or(0.85) as f32;
                    s.overlay_bg_alpha = if transparent { 0.0 } else { alpha };
                    s.overlay_x = -1.0;
                    s.overlay_y = -1.0;
                    s.floating_x = -1.0;
                    s.floating_y = -1.0;
                    s.output_dir = default_output_dir().to_string_lossy().into_owned();
                    log::info!("Налаштування перенесено з {}", old.display());
                    return s.sanitised();
                }
            }
        }
        Settings::default()
    }

    fn sanitised(mut self) -> Self {
        // одне з'єднання Live API живе ~10 хв (GoAway приходить приблизно за 60 с до розриву)
        self.rotate_hard_min = self.rotate_hard_min.clamp(1.0, 9.8);
        self.rotate_soft_min = self.rotate_soft_min.clamp(0.5, self.rotate_hard_min);
        self.timer_stop_after_min = self.timer_stop_after_min.clamp(1, 24 * 60);
        self.sys_duck_level = self.sys_duck_level.clamp(crate::winmix::MIN_DUCK, 1.0);
        self.pass_voice = self.pass_voice.clamp(0.0, 1.0);
        self.pass_bg = self.pass_bg.clamp(0.0, 1.5);
        if !["off", "speech", "always"].contains(&self.sys_duck_mode.as_str()) {
            self.sys_duck_mode = "speech".into();
        }
        if !["gemini", "whisper"].contains(&self.trn_engine.as_str()) {
            self.trn_engine = "gemini".into();
        }
        if self.trn_whisper_model.trim().is_empty() {
            self.trn_whisper_model = crate::whisper::DEFAULT_MODEL.into();
        }
        if !["gemini", "whisper", "off"].contains(&self.meet_live.as_str()) {
            self.meet_live = "gemini".into();
        }
        // старі коди мов: «zh» і «pt» тепер мають варіанти
        for l in [&mut self.source_lang, &mut self.target_lang] {
            match l.as_str() { "zh" => *l = "zh-Hans".into(), "pt" => *l = "pt-BR".into(), _ => {} }
        }
        if self.cap_lang.is_empty() { self.cap_lang = "auto".into(); }
        if !["live", "blocks", "reviewed"].contains(&self.overlay_mode.as_str()) { self.overlay_mode = "live".into(); }
        self.cue_chars = self.cue_chars.clamp(24, 80);
        self.cue_cps = self.cue_cps.clamp(8.0, 30.0);
        if self.mqtt_filter.is_empty() { self.mqtt_filter = "all".into(); }
        if self.mqtt2_filter.is_empty() { self.mqtt2_filter = "all".into(); }
        if !["gemini", "whisper"].contains(&self.cap_engine.as_str()) {
            self.cap_engine = "gemini".into();
        }
        if !["others", "me", "both"].contains(&self.cap_source.as_str()) {
            self.cap_source = "others".into();
        }
        if !["system", "loopback", "device"].contains(&self.meet_source.as_str()) {
            self.meet_source = "loopback".into();
        }
        if !["after", "at"].contains(&self.timer_stop_mode.as_str()) {
            self.timer_stop_mode = "after".into();
        }
        if !["once", "daily", "weekdays"].contains(&self.timer_start_repeat.as_str()) {
            self.timer_start_repeat = "once".into();
        }
        if self.config_rev < 1 {
            // 0.2.1: нова модель за замовчуванням; чужий вибір моделі не чіпаємо
            if self.model.trim() == LEGACY_MODEL || self.model.trim().is_empty() {
                self.model = DEFAULT_MODEL.into();
            }
            self.config_rev = CONFIG_REV;
        }
        if ![BACKEND_GEMINI_KEY, BACKEND_VERTEX_ADC, BACKEND_VERTEX_SA, BACKEND_VERTEX_EXPRESS].contains(&self.backend.as_str()) {
            self.backend = BACKEND_GEMINI_KEY.into();
        }
        if self.output_dir.trim().is_empty() {
            self.output_dir = default_output_dir().to_string_lossy().into_owned();
        }
        self.overlay_lines = self.overlay_lines.clamp(1, 10);
        self.overlay_font_size = self.overlay_font_size.clamp(10.0, 120.0);
        self.overlay_width = self.overlay_width.clamp(300.0, 5000.0);
        self.window_w = self.window_w.clamp(900.0, 5000.0);
        self.window_h = self.window_h.clamp(600.0, 4000.0);
        self
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = Self::path();
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, p)
    }

    /// Текст systemInstruction для сесії з урахуванням напрямку (глосарій розвертається для зворотного).
    /// None, якщо інструкції вимкнено або порожні.
    /// Викликається на effective(): мови вже переставлені під напрямок сесії.
    pub fn system_instruction(&self) -> Option<String> {
        if !self.instructions_enabled {
            return None;
        }
        let fwd_src = if self.is_reverse() { &self.target_lang } else { &self.source_lang };
        let (text, _) = build_instruction(&InstructionInput {
            src: &self.source_lang, tgt: &self.target_lang, glossary_left: fwd_src,
            text: if self.is_reverse() { &self.instructions_text_rev } else { &self.instructions_text },
            glossary: &self.glossary_text, file: &self.glossary_file,
        });
        (!text.is_empty()).then_some(text)
    }

    /// Для інтерфейсу: інструкція прямого чи зворотного напрямку з «сирих» налаштувань.
    pub fn instruction_preview(&self, reverse: bool) -> (String, InstructionInfo) {
        let (src, tgt) = if reverse { (&self.target_lang, &self.source_lang) } else { (&self.source_lang, &self.target_lang) };
        build_instruction(&InstructionInput {
            src, tgt, glossary_left: &self.source_lang,
            text: if reverse { &self.instructions_text_rev } else { &self.instructions_text },
            glossary: &self.glossary_text, file: &self.glossary_file,
        })
    }

    /// Терміни з поля й файлу глосарія (обидві колонки, без розділів інструкцій) для словника розпізнавання.
    pub fn glossary_terms(&self, limit: usize) -> Vec<String> {
        let mut lines: Vec<String> = self.glossary_text.lines().map(String::from).collect();
        if let Ok(b) = std::fs::read(self.glossary_file.trim()) {
            let mut in_instr = false;
            for l in String::from_utf8_lossy(&b).lines() {
                let t = l.trim();
                if t.starts_with('[') && t.ends_with(']') {
                    in_instr = t.to_lowercase().contains("instruction") || t.contains("інструкц");
                    continue;
                }
                if !in_instr {
                    lines.push(l.to_string());
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut out = vec![];
        for l in lines {
            if let Some((a, b)) = parse_glossary_line(&l) {
                for term in std::iter::once(a).chain(b) {
                    if term.chars().count() <= 60 && seen.insert(term.to_lowercase()) {
                        out.push(term);
                    }
                }
            }
            if out.len() >= limit {
                break;
            }
        }
        out.truncate(limit);
        out
    }

    /// Готовий голос або None (відтворення голосу мовця).
    pub fn voice(&self) -> Option<&str> {
        let v = self.voice_name.trim();
        (!v.is_empty()).then_some(v)
    }

    pub fn is_reverse(&self) -> bool {
        self.direction == "reverse"
    }

    /// Налаштування для запуску з урахуванням напрямку.
    pub fn effective(&self) -> Settings {
        let mut e = self.clone();
        if self.is_reverse() {
            std::mem::swap(&mut e.source_lang, &mut e.target_lang);
            if self.reverse_input_device != DEV_SAME {
                e.input_kind = "device".into();
                e.input_device = self.reverse_input_device.clone();
            }
            if self.reverse_output_device != DEV_SAME {
                e.output_device = self.reverse_output_device.clone();
            }
            if self.reverse_monitor_device != DEV_SAME {
                e.monitor_device = self.reverse_monitor_device.clone();
            }
            if self.voice_name_rev.trim() != "=" {
                e.voice_name = self.voice_name_rev.trim().to_string();
            }
        }
        e
    }

    /// Налаштування двох паралельних сесій: пряма (співрозмовник → я) і зворотна (я → співрозмовник).
    /// Зворотна слухає мій мікрофон і говорить у віртуальний мікрофон; приглушення інших програм,
    /// оригінал через STRILA і MQTT лишаються за прямою, мій живий голос у кабелі — за зворотною.
    pub fn parallel_pair(&self) -> (Settings, Settings) {
        let mut f = self.clone();
        f.direction = "forward".into();
        let mut f = f.effective();
        f.vmic_own_voice = false;
        if f.vmic_route != "both" {
            // переклад співрозмовника не йде у віртуальний мікрофон: його чую лише я
            f.vmic_route = "reverse".into();
        }

        let mut r = self.clone();
        r.direction = "reverse".into();
        let mut r = r.effective();
        if self.reverse_input_device == DEV_SAME {
            r.input_kind = "device".into();
            r.input_device = if self.vmic_own_device == DEV_SAME || self.vmic_own_device.is_empty() {
                DEV_DEFAULT.into()
            } else {
                self.vmic_own_device.clone()
            };
        }
        r.input_channel = "mix".into();
        if self.vmic_enabled {
            // мій переклад звучить у віртуальному мікрофоні, а не в моїх навушниках
            if self.reverse_output_device == DEV_SAME { r.output_device = DEV_NONE.into(); }
            if self.reverse_monitor_device == DEV_SAME { r.monitor_device = DEV_NONE.into(); }
        }
        r.sys_duck_mode = "off".into();
        r.pass_enabled = false;
        r.mqtt_enabled = false;
        r.file_play_source = false;
        (f, r)
    }

    #[allow(dead_code)]
    pub fn is_vertex(&self) -> bool {
        self.backend != BACKEND_GEMINI_KEY
    }
}

/// Готові стилі субтитрів.
pub struct OverlayPreset {
    pub name_uk: &'static str,
    pub name_en: &'static str,
    pub fg: &'static str,
    pub bg: &'static str,
    pub bg_alpha: f32,
    pub outline_px: f32,
    pub outline_fg: &'static str,
    pub shadow: bool,
    pub bold: bool,
    pub font_size: Option<f32>,
    pub source_fg: &'static str,
}

pub const PRESETS: &[OverlayPreset] = &[
    OverlayPreset { name_uk: "Класичні: біле на темному", name_en: "Classic: white on dark", fg: "#FFFFFF", bg: "#101010",
        bg_alpha: 0.82, outline_px: 0.0, outline_fg: "#000000", shadow: false, bold: true, font_size: None, source_fg: "#B0B0B0" },
    OverlayPreset { name_uk: "Кіно: жовті з обведенням", name_en: "Cinema: yellow with outline", fg: "#FFE14D", bg: "#000000",
        bg_alpha: 0.0, outline_px: 2.5, outline_fg: "#000000", shadow: true, bold: true, font_size: None, source_fg: "#E5E5E5" },
    OverlayPreset { name_uk: "Прозорі: білі з обведенням", name_en: "Transparent: white with outline", fg: "#FFFFFF", bg: "#000000",
        bg_alpha: 0.0, outline_px: 2.5, outline_fg: "#000000", shadow: true, bold: true, font_size: None, source_fg: "#D0D0D0" },
    OverlayPreset { name_uk: "Скло: напівпрозоре тло", name_en: "Glass: translucent background", fg: "#FFFFFF", bg: "#1E293B",
        bg_alpha: 0.45, outline_px: 1.0, outline_fg: "#0F172A", shadow: false, bold: true, font_size: None, source_fg: "#CBD5E1" },
    OverlayPreset { name_uk: "Світлі: темне на білому", name_en: "Light: dark on white", fg: "#111111", bg: "#F7F7F2",
        bg_alpha: 0.92, outline_px: 0.0, outline_fg: "#FFFFFF", shadow: false, bold: false, font_size: None, source_fg: "#555555" },
    OverlayPreset { name_uk: "Проєктор: великі, контрастні", name_en: "Projector: large, high contrast", fg: "#FFFFFF", bg: "#000000",
        bg_alpha: 1.0, outline_px: 0.0, outline_fg: "#000000", shadow: false, bold: true, font_size: Some(46.0), source_fg: "#BBBBBB" },
    OverlayPreset { name_uk: "Хромакей для OBS", name_en: "Chroma key for OBS", fg: "#FFFFFF", bg: "#00B140",
        bg_alpha: 1.0, outline_px: 2.0, outline_fg: "#000000", shadow: false, bold: true, font_size: None, source_fg: "#FFFFFF" },
];

impl Settings {
    pub fn apply_preset(&mut self, p: &OverlayPreset) {
        self.overlay_fg = p.fg.into();
        self.overlay_bg = p.bg.into();
        self.overlay_bg_alpha = p.bg_alpha;
        self.overlay_outline_px = p.outline_px;
        self.overlay_outline_fg = p.outline_fg.into();
        self.overlay_shadow = p.shadow;
        self.overlay_bold = p.bold;
        self.overlay_source_fg = p.source_fg.into();
        self.overlay_text_alpha = 1.0;
        if let Some(fs) = p.font_size {
            self.overlay_font_size = fs;
        }
    }
}

pub fn parse_hex(s: &str) -> [u8; 3] {
    let h = s.trim_start_matches('#');
    if h.len() >= 6 {
        let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(255);
        [p(0), p(2), p(4)]
    } else {
        [255, 255, 255]
    }
}

pub fn to_hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_effective() {
        let mut s = Settings::default();
        s.input_kind = "loopback".into();
        s.reverse_output_device = "CABLE Input".into();
        let e = s.effective();
        assert_eq!((e.source_lang.as_str(), e.target_lang.as_str()), ("en", "uk"));
        s.direction = "reverse".into();
        let e = s.effective();
        assert_eq!((e.source_lang.as_str(), e.target_lang.as_str(), e.input_kind.as_str()), ("uk", "en", "loopback"));
        assert_eq!(e.output_device, "CABLE Input");
        s.reverse_input_device = "Headset".into();
        assert_eq!(s.effective().input_kind, "device");
    }
    #[test]
    fn parallel_pair_splits_roles() {
        let mut s = Settings::default();
        s.source_lang = "en".into();
        s.target_lang = "uk".into();
        s.input_kind = "system".into();
        s.output_device = "Headphones".into();
        s.vmic_enabled = true;
        s.vmic_own_voice = true;
        s.sys_duck_mode = "speech".into();
        s.pass_enabled = true;
        s.mqtt_enabled = true;
        s.direction = "reverse".into();
        s.voice_name = "Kore".into();
        s.voice_name_rev = "Charon".into();
        let (f, r) = s.parallel_pair();
        assert_eq!((f.voice(), r.voice()), (Some("Kore"), Some("Charon")));
        s.voice_name_rev = "=".into();
        assert_eq!(s.parallel_pair().1.voice(), Some("Kore"));
        s.voice_name_rev = String::new();
        assert_eq!(s.parallel_pair().1.voice(), None);
        s.voice_name_rev = "Charon".into();
        let (f, r) = s.parallel_pair();
        assert_eq!((f.source_lang.as_str(), f.target_lang.as_str()), ("en", "uk"));
        assert_eq!(f.input_kind, "system");
        assert!(!f.vmic_own_voice && f.mqtt_enabled && f.pass_enabled);
        assert_eq!((r.source_lang.as_str(), r.target_lang.as_str()), ("uk", "en"));
        assert_eq!((r.input_kind.as_str(), r.input_device.as_str()), ("device", DEV_DEFAULT));
        assert_eq!(r.output_device, DEV_NONE);
        assert!(r.is_reverse() && r.vmic_own_voice && !r.mqtt_enabled && !r.pass_enabled);
        assert_eq!(r.sys_duck_mode, "off");
        // без віртуального мікрофона мій переклад лишається в навушниках
        s.vmic_enabled = false;
        assert_eq!(s.parallel_pair().1.output_device, "Headphones");
    }

    #[test]
    fn migration_helpers() {
        assert_eq!(migrate_device("(вимкнено)"), DEV_NONE);
        assert_eq!(migrate_device("CABLE Output (VB-Audio Virtual Cable) [WASAPI]"), "CABLE Output (VB-Audio Virtual Cable)");
        assert_eq!(parse_hex("#FFE14D"), [255, 225, 77]);
        assert_eq!(to_hex([1, 2, 255]), "#0102FF");
    }
}

fn rev_zero() -> u32 {
    0
}

/// Підсумок зібраної інструкції для інтерфейсу.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstructionInfo {
    pub chars: usize,
    pub terms: usize,
    pub keep: usize,
    /// Скільки розділів інструкцій із файлу застосовано до цього напрямку.
    pub file_sections: usize,
    pub truncated: bool,
    pub file_error: Option<String>,
}

impl InstructionInfo {
    /// Грубо: ~4 символи на токен для латиниці, ~2.5 для кирилиці; беремо обережні 3.
    pub fn approx_tokens(&self) -> usize {
        self.chars.div_ceil(3)
    }
}

/// Вхід для збирання systemInstruction однієї сесії.
pub struct InstructionInput<'a> {
    /// Мова мовця і мова перекладу саме цієї сесії.
    pub src: &'a str,
    pub tgt: &'a str,
    /// Мова лівої колонки глосарія з поля (мова джерела прямого напрямку).
    pub glossary_left: &'a str,
    /// Інструкції для цього напрямку з інтерфейсу.
    pub text: &'a str,
    pub glossary: &'a str,
    pub file: &'a str,
}

/// Один рядок глосарія: «термін → переклад» або «термін» (не перекладати).
/// Роздільники за пріоритетом: табуляція, «=», «→», «->», «;», «,». Рядки з # ігноруються.
pub fn parse_glossary_line(line: &str) -> Option<(String, Option<String>)> {
    let l = line.trim().trim_start_matches('\u{feff}');
    if l.is_empty() || l.starts_with('#') || l.starts_with("//") {
        return None;
    }
    let clean = |x: &str| x.trim().trim_matches(|c| c == '"' || c == '\'' || c == '«' || c == '»').trim().to_string();
    for sep in ["\t", "=", "→", "->", ";", ","] {
        if let Some((a, b)) = l.split_once(sep) {
            let (a, b) = (clean(a), clean(b));
            if a.is_empty() {
                return None;
            }
            return Some((a, (!b.is_empty()).then_some(b)));
        }
    }
    let a = clean(l);
    (!a.is_empty()).then_some((a, None))
}

/// Розділ файлу профілю.
enum Section {
    /// Глосарій; мова лівої колонки (None = як у полі глосарія).
    Glossary(Option<String>),
    /// Інструкції; чи застосовуються до поточного напрямку.
    Instructions(bool),
    Unknown,
}

fn lang_matches(pattern: &str, code: &str) -> bool {
    let p = pattern.trim().to_lowercase();
    p == "*" || p == "any" || p.is_empty() || p == code.to_lowercase()
}

/// Заголовок розділу: `[instructions en>uk]`, `[instructions *>uk]`, `[instructions all]`,
/// `[glossary en-uk]` (ліва колонка англійська, діє в обидва боки), `[glossary uk>en]` (лише для UK → EN),
/// `[glossary]`.
fn parse_section(line: &str, src: &str, tgt: &str) -> Option<Section> {
    let l = line.trim();
    let inner = l.strip_prefix('[')?.strip_suffix(']')?.trim().to_lowercase();
    let (kind, arg) = inner.split_once(char::is_whitespace).map(|(k, a)| (k.to_string(), a.trim().to_string())).unwrap_or((inner.clone(), String::new()));
    Some(match kind.as_str() {
        "glossary" | "глосарій" => {
            if let Some((a, b)) = arg.split_once('>') {
                // односторонній: лише для сесії a → b (напр. розмовні варіанти мовця)
                if lang_matches(a, src) && lang_matches(b, tgt) {
                    Section::Glossary(Some(src.to_string()))
                } else {
                    Section::Unknown
                }
            } else {
                let left = arg.split(['-', '=', '/', '|']).next().map(str::trim).filter(|x| !x.is_empty()).map(str::to_string);
                Section::Glossary(left)
            }
        }
        "instructions" | "instruction" | "інструкції" => {
            if arg.is_empty() || arg == "all" || arg == "*" {
                Section::Instructions(true)
            } else if let Some((a, b)) = arg.split_once('>') {
                Section::Instructions(lang_matches(a, src) && lang_matches(b, tgt))
            } else {
                Section::Instructions(false)
            }
        }
        _ => Section::Unknown,
    })
}

/// Збирає systemInstruction для однієї сесії: інструкції з файлу профілю для цього напрямку,
/// інструкції з інтерфейсу, потім глосарій (поле і файл), повернутий під напрямок сесії.
pub fn build_instruction(inp: &InstructionInput) -> (String, InstructionInfo) {
    let mut info = InstructionInfo::default();
    let mut file_instr: Vec<String> = vec![];
    // (ліва мова, рядок)
    let mut gloss: Vec<(Option<String>, String)> = inp.glossary.lines().map(|l| (None, l.to_string())).collect();
    let file = inp.file.trim();
    if !file.is_empty() {
        match std::fs::read(file) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                let mut sec = Section::Glossary(None);
                let mut cur: Vec<String> = vec![];
                let flush = |cur: &mut Vec<String>, out: &mut Vec<String>, info: &mut InstructionInfo| {
                    let t = cur.join("\n").trim().to_string();
                    if !t.is_empty() {
                        out.push(t);
                        info.file_sections += 1;
                    }
                    cur.clear();
                };
                for line in text.lines() {
                    if let Some(next) = parse_section(line, inp.src, inp.tgt) {
                        if matches!(sec, Section::Instructions(true)) {
                            flush(&mut cur, &mut file_instr, &mut info);
                        }
                        cur.clear();
                        sec = next;
                        continue;
                    }
                    match &sec {
                        Section::Glossary(left) => gloss.push((left.clone(), line.to_string())),
                        Section::Instructions(true) => {
                            if !line.trim_start().starts_with('#') {
                                cur.push(line.to_string());
                            }
                        }
                        _ => {}
                    }
                }
                if matches!(sec, Section::Instructions(true)) {
                    flush(&mut cur, &mut file_instr, &mut info);
                }
            }
            Err(e) => info.file_error = Some(e.to_string()),
        }
    }
    let mut pairs = vec![];
    let mut keep = vec![];
    let mut seen = std::collections::HashSet::new();
    for (left, l) in &gloss {
        if let Some((a, b)) = parse_glossary_line(l) {
            match b {
                Some(b) => {
                    let left = left.as_deref().unwrap_or(inp.glossary_left);
                    let (from, to) = if left.eq_ignore_ascii_case(inp.src) { (a, b) } else { (b, a) };
                    if seen.insert(from.to_lowercase()) {
                        pairs.push(format!("- \"{from}\" → \"{to}\""));
                    }
                }
                None => {
                    if seen.insert(a.to_lowercase()) {
                        keep.push(format!("\"{a}\""));
                    }
                }
            }
        }
    }
    let mut out = String::new();
    for block in file_instr.iter().map(String::as_str).chain(std::iter::once(inp.text.trim())) {
        if block.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(block);
    }
    let fits = |out: &str, add: &str| out.chars().count() + add.chars().count() + 1 <= INSTRUCTION_MAX_CHARS;
    let push = |out: &mut String, s: &str| {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(s);
    };
    if !pairs.is_empty() {
        let head = format!("{}Terminology: always translate these terms exactly as given:", if out.is_empty() { "" } else { "\n" });
        if fits(&out, &head) {
            push(&mut out, &head);
            for p in &pairs {
                if !fits(&out, p) {
                    info.truncated = true;
                    break;
                }
                push(&mut out, p);
                info.terms += 1;
            }
        } else {
            info.truncated = true;
        }
    }
    if !keep.is_empty() && !info.truncated {
        let mut s = format!("{}Keep these names and terms unchanged (do not translate): ", if out.is_empty() { "" } else { "\n" });
        for (i, k) in keep.iter().enumerate() {
            let add = if i == 0 { k.clone() } else { format!(", {k}") };
            if !fits(&out, &format!("{s}{add}")) {
                info.truncated = true;
                break;
            }
            s.push_str(&add);
            info.keep += 1;
        }
        if info.keep > 0 {
            push(&mut out, &s);
        }
    }
    if out.chars().count() > INSTRUCTION_MAX_CHARS {
        out = out.chars().take(INSTRUCTION_MAX_CHARS).collect();
        info.truncated = true;
    }
    info.chars = out.chars().count();
    (out, info)
}

#[cfg(test)]
mod instruction_tests {
    use super::*;

    #[test]
    fn glossary_lines() {
        assert_eq!(parse_glossary_line("project manager\tкерівник проєкту"),
                   Some(("project manager".into(), Some("керівник проєкту".into()))));
        assert_eq!(parse_glossary_line("\"NWR\""), Some(("NWR".into(), None)));
        assert_eq!(parse_glossary_line("action item = доручення"),
                   Some(("action item".into(), Some("доручення".into()))));
        assert_eq!(parse_glossary_line("# коментар"), None);
        assert_eq!(parse_glossary_line("   "), None);
    }

    fn inp<'a>(src: &'a str, tgt: &'a str, text: &'a str, g: &'a str, file: &'a str) -> InstructionInput<'a> {
        InstructionInput { src, tgt, glossary_left: "en", text, glossary: g, file }
    }

    #[test]
    fn builds_and_reverses() {
        let g = "steering committee = керівний комітет\nNWR\nNWR\n";
        let (f, i) = build_instruction(&inp("en", "uk", "Formal register.", g, ""));
        assert!(f.starts_with("Formal register."));
        assert!(f.contains("\"steering committee\" → \"керівний комітет\""));
        assert!(f.contains("unchanged") && f.contains("\"NWR\""));
        assert_eq!((i.terms, i.keep, i.truncated), (1, 1, false));
        let (r, _) = build_instruction(&inp("uk", "en", "", g, ""));
        assert!(r.contains("\"керівний комітет\" → \"steering committee\""));
        assert!(r.starts_with("Terminology"));
    }

    #[test]
    fn profile_file_sections() {
        let dir = std::env::temp_dir().join(format!("strila-prof-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("p.txt");
        std::fs::write(&f, "# профіль\n[instructions en>uk]\nEN to UK rules.\n[instructions uk>en]\nUK to EN rules.\n[instructions all]\nShared rule.\n[glossary uk-en]\nдоручення = action item\n").unwrap();
        let fp = f.to_string_lossy().to_string();
        let (a, ia) = build_instruction(&inp("en", "uk", "Meeting today.", "", &fp));
        assert!(a.starts_with("EN to UK rules.\n\nShared rule.\n\nMeeting today."), "{a}");
        assert!(!a.contains("UK to EN rules."));
        assert!(a.contains("\"action item\" → \"доручення\""), "{a}");
        assert_eq!(ia.file_sections, 2);
        let (b, _) = build_instruction(&inp("uk", "en", "", "", &fp));
        assert!(b.starts_with("UK to EN rules.") && b.contains("\"доручення\" → \"action item\""), "{b}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_way_glossary_and_reverse_settings() {
        let dir = std::env::temp_dir().join(format!("strila-ow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("p.txt");
        std::fs::write(&f, "[glossary en-uk]\nsteering committee = керівний комітет\n[glossary uk>en]\nкерівна група = steering committee\nТЕО = feasibility study\n").unwrap();
        let fp = f.to_string_lossy().to_string();
        let (fwd, i) = build_instruction(&inp("en", "uk", "", "", &fp));
        assert_eq!(i.terms, 1, "{fwd}");
        assert!(!fwd.contains("ТЕО") && !fwd.contains("керівна група"));
        let (rev, i) = build_instruction(&inp("uk", "en", "", "", &fp));
        assert_eq!(i.terms, 3, "{rev}");
        assert!(rev.contains("\"керівна група\" → \"steering committee\"") && rev.contains("\"ТЕО\""));
        // реальний шлях: налаштування з напрямком reverse після effective()
        let mut s = Settings::default();
        s.instructions_text = "FWD".into();
        s.instructions_text_rev = "REV".into();
        s.glossary_text = "work package = робочий пакет".into();
        s.glossary_file = fp.clone();
        let fw = s.effective().system_instruction().unwrap();
        assert!(fw.starts_with("FWD") && fw.contains("\"work package\" → \"робочий пакет\""), "{fw}");
        s.direction = "reverse".into();
        let rv = s.effective().system_instruction().unwrap();
        assert!(rv.starts_with("REV") && rv.contains("\"робочий пакет\" → \"work package\"") && rv.contains("ТЕО"), "{rv}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn glossary_terms_skip_instructions() {
        let mut s = Settings::default();
        s.glossary_text = "NWR\nrolling stock = рухомий склад".into();
        let t = s.glossary_terms(100);
        assert_eq!(t, vec!["NWR", "rolling stock", "рухомий склад"]);
        s.glossary_file = concat!(env!("CARGO_MANIFEST_DIR"), "/profiles/example-en-uk.txt").into();
        let t = s.glossary_terms(1000);
        assert!(t.iter().any(|x| x == "керівний комітет") && !t.iter().any(|x| x.starts_with("Context:")), "{t:?}");
    }

    #[test]
    fn shipped_example_profile_parses() {
        let fp = concat!(env!("CARGO_MANIFEST_DIR"), "/profiles/example-en-uk.txt");
        for (s, t) in [("en", "uk"), ("uk", "en")] {
            let (x, i) = build_instruction(&inp(s, t, "", "", fp));
            assert!(i.file_error.is_none() && !i.truncated, "{i:?}");
            assert!(i.file_sections >= 1 && i.terms >= 10, "{i:?}");
            assert!(i.approx_tokens() < 2500, "{s}>{t}: {} tokens", i.approx_tokens());
            assert!(x.contains("NWR"));
        }
        let (x, _) = build_instruction(&inp("en", "uk", "", "", fp));
        assert!(x.contains("\"steering committee\" → \"керівний комітет\""), "{x}");
    }

    #[test]
    fn truncates_and_reports_missing_file() {
        let g: String = (0..2000).map(|n| format!("term{n} = переклад{n}\n")).collect();
        let (t, i) = build_instruction(&inp("en", "uk", "", &g, "Z:/no/such/file.txt"));
        assert!(i.truncated && t.chars().count() <= INSTRUCTION_MAX_CHARS);
        assert!(i.file_error.is_some());
    }

    #[test]
    fn migrates_legacy_model_once() {
        let s: Settings = serde_json::from_str(r#"{"model":"gemini-3.5-live-translate-preview"}"#).unwrap();
        assert_eq!(s.config_rev, 0);
        let s = s.sanitised();
        assert_eq!(s.model, DEFAULT_MODEL);
        let mut kept: Settings = serde_json::from_str(r#"{"model":"gemini-3.5-live-translate-preview","config_rev":1}"#).unwrap();
        kept = kept.sanitised();
        assert_eq!(kept.model, LEGACY_MODEL);
    }
}

