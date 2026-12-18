//! Мови, які підтримує живий переклад Gemini (таблиця supported languages у документації Live Translate),
//! з самоназвою, англійською назвою (для підказок моделям) і локаллю для розпізнавання мовлення.

/// (код BCP-47, самоназва, англійська назва, локаль для розпізнавання)
pub const ALL: &[(&str, &str, &str, &str)] = &[
    ("uk", "Українська", "Ukrainian", "uk-UA"),
    ("en", "English", "English", "en-US"),
    ("af", "Afrikaans", "Afrikaans", "af-ZA"),
    ("ak", "Akan", "Akan", "ak-GH"),
    ("sq", "Shqip", "Albanian", "sq-AL"),
    ("am", "አማርኛ", "Amharic", "am-ET"),
    ("ar", "العربية", "Arabic", "ar-SA"),
    ("hy", "Հայերեն", "Armenian", "hy-AM"),
    ("az", "Azərbaycan", "Azerbaijani", "az-AZ"),
    ("eu", "Euskara", "Basque", "eu-ES"),
    ("be", "Беларуская", "Belarusian", "be-BY"),
    ("bn", "বাংলা", "Bengali", "bn-BD"),
    ("bg", "Български", "Bulgarian", "bg-BG"),
    ("my", "မြန်မာ", "Burmese", "my-MM"),
    ("ca", "Català", "Catalan", "ca-ES"),
    ("zh-Hans", "中文（简体）", "Chinese (Simplified)", "zh-CN"),
    ("zh-Hant", "中文（繁體）", "Chinese (Traditional)", "zh-TW"),
    ("hr", "Hrvatski", "Croatian", "hr-HR"),
    ("cs", "Čeština", "Czech", "cs-CZ"),
    ("da", "Dansk", "Danish", "da-DK"),
    ("nl", "Nederlands", "Dutch", "nl-NL"),
    ("et", "Eesti", "Estonian", "et-EE"),
    ("fil", "Filipino", "Filipino", "fil-PH"),
    ("fi", "Suomi", "Finnish", "fi-FI"),
    ("fr", "Français", "French", "fr-FR"),
    ("gl", "Galego", "Galician", "gl-ES"),
    ("ka", "ქართული", "Georgian", "ka-GE"),
    ("de", "Deutsch", "German", "de-DE"),
    ("el", "Ελληνικά", "Greek", "el-GR"),
    ("gu", "ગુજરાતી", "Gujarati", "gu-IN"),
    ("ha", "Hausa", "Hausa", "ha-NG"),
    ("he", "עברית", "Hebrew", "he-IL"),
    ("hi", "हिन्दी", "Hindi", "hi-IN"),
    ("hu", "Magyar", "Hungarian", "hu-HU"),
    ("is", "Íslenska", "Icelandic", "is-IS"),
    ("id", "Bahasa Indonesia", "Indonesian", "id-ID"),
    ("it", "Italiano", "Italian", "it-IT"),
    ("ja", "日本語", "Japanese", "ja-JP"),
    ("jv", "Basa Jawa", "Javanese", "jv-ID"),
    ("kn", "ಕನ್ನಡ", "Kannada", "kn-IN"),
    ("kk", "Қазақ", "Kazakh", "kk-KZ"),
    ("km", "ខ្មែរ", "Khmer", "km-KH"),
    ("rw", "Kinyarwanda", "Kinyarwanda", "rw-RW"),
    ("ko", "한국어", "Korean", "ko-KR"),
    ("lo", "ລາວ", "Lao", "lo-LA"),
    ("lv", "Latviešu", "Latvian", "lv-LV"),
    ("lt", "Lietuvių", "Lithuanian", "lt-LT"),
    ("mk", "Македонски", "Macedonian", "mk-MK"),
    ("ms", "Bahasa Melayu", "Malay", "ms-MY"),
    ("ml", "മലയാളം", "Malayalam", "ml-IN"),
    ("mr", "मराठी", "Marathi", "mr-IN"),
    ("mn", "Монгол", "Mongolian", "mn-MN"),
    ("ne", "नेपाली", "Nepali", "ne-NP"),
    ("no", "Norsk", "Norwegian", "no-NO"),
    ("nb", "Norsk bokmål", "Norwegian Bokmål", "nb-NO"),
    ("fa", "فارسی", "Persian", "fa-IR"),
    ("pl", "Polski", "Polish", "pl-PL"),
    ("pt-BR", "Português (Brasil)", "Portuguese (Brazil)", "pt-BR"),
    ("pt-PT", "Português (Portugal)", "Portuguese (Portugal)", "pt-PT"),
    ("pa", "ਪੰਜਾਬੀ", "Punjabi", "pa-IN"),
    ("ro", "Română", "Romanian", "ro-RO"),
    ("ru", "Русский", "Russian", "ru-RU"),
    ("sr", "Српски", "Serbian", "sr-RS"),
    ("sd", "سنڌي", "Sindhi", "sd-PK"),
    ("si", "සිංහල", "Sinhala", "si-LK"),
    ("sk", "Slovenčina", "Slovak", "sk-SK"),
    ("sl", "Slovenščina", "Slovenian", "sl-SI"),
    ("es", "Español", "Spanish", "es-ES"),
    ("su", "Basa Sunda", "Sundanese", "su-ID"),
    ("sw", "Kiswahili", "Swahili", "sw-KE"),
    ("sv", "Svenska", "Swedish", "sv-SE"),
    ("ta", "தமிழ்", "Tamil", "ta-IN"),
    ("te", "తెలుగు", "Telugu", "te-IN"),
    ("th", "ไทย", "Thai", "th-TH"),
    ("tr", "Türkçe", "Turkish", "tr-TR"),
    ("ur", "اردو", "Urdu", "ur-PK"),
    ("uz", "Oʻzbek", "Uzbek", "uz-UZ"),
    ("vi", "Tiếng Việt", "Vietnamese", "vi-VN"),
    ("zu", "isiZulu", "Zulu", "zu-ZA"),
];

fn find(code: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static str)> {
    let c = code.trim();
    ALL.iter().find(|l| l.0.eq_ignore_ascii_case(c))
        .or_else(|| {
            // старі збережені коди: «zh» → спрощена, «pt» → бразильська
            let b = c.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
            match b.as_str() {
                "zh" => ALL.iter().find(|l| l.0 == "zh-Hans"),
                "pt" => ALL.iter().find(|l| l.0 == "pt-BR"),
                _ => ALL.iter().find(|l| l.0.eq_ignore_ascii_case(&b)),
            }
        })
}

/// Самоназва мови («Українська»), або сам код, якщо мови немає в переліку.
pub fn native(code: &str) -> String {
    find(code).map(|l| l.1.to_string()).unwrap_or_else(|| code.to_string())
}

/// Англійська назва для підказок моделям.
pub fn english(code: &str) -> &'static str {
    find(code).map(|l| l.2).unwrap_or("the target language")
}

/// Локаль для розпізнавання мовлення («uk» → «uk-UA»).
pub fn locale(code: &str) -> String {
    find(code).map(|l| l.3.to_string()).unwrap_or_else(|| code.to_string())
}

/// Підпис у списках: «UK · Українська».
pub fn label(code: &str) -> String {
    format!("{} · {}", code.to_uppercase(), native(code))
}

/// Чи є мова в переліку підтримуваних.
pub fn known(code: &str) -> bool {
    find(code).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_locales() {
        assert_eq!(ALL.len(), 79);
        assert_eq!(label("uk"), "UK · Українська");
        assert_eq!(locale("en"), "en-US");
        assert_eq!(english("pt"), "Portuguese (Brazil)");
        assert_eq!(native("zh-hant"), "中文（繁體）");
        assert!(!known("xx"));
        let mut codes: Vec<&str> = ALL.iter().map(|l| l.0).collect();
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), 79);
    }
}
