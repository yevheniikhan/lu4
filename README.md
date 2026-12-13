<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-light.svg">
  <img src="assets/logo.svg" width="64" alt="STRILA logo">
</picture>

# STRILA

*Smart Translation (STRILA, від «Smart TRanslation In Live Audio»; і так, «стріла»).*

**Синхронний переклад мовлення англійська ⇄ українська для Windows** на базі Gemini Live Translate.
Програма слухає мовця (мікрофон, звук Zoom / Meet / Webex або аудіофайл), показує оригінал і переклад
у реальному часі, озвучує переклад, виводить субтитри поверх усіх вікон і зберігає весь діалог.

*Live English ⇄ Ukrainian speech translation for Windows, powered by Gemini Live Translate.
[English below](#english).*

### Огляд за хвилину

[![Анімаційний огляд STRILA: як працює переклад, один вихід для оригіналу й перекладу, субтитри, таймер, транскрибування, вузли для команди](docs/media/strila-overview.gif)](docs/media/strila-overview.mp4)

*Відео у високій якості: [strila-overview.mp4](docs/media/strila-overview.mp4) (52 с, без звуку).*

![Головне вікно STRILA](docs/images/main-dark-uk.png)

> Версія **0.4.1 beta**. Програма в активному тестуванні: інтерфейс і формат налаштувань ще можуть змінюватися.

---

## Можливості

- **Переклад наживо** EN → UK та UK → EN (і будь-яка інша пара з ~28 мов, які підтримує модель) з голосом перекладу.
- **Миттєве перемикання напрямку**: кнопка в тулбарі, на плаваючій панелі або **F8**.
- **Довгі сесії без пауз**: з'єднання Gemini Live живе близько 10 хвилин, тому STRILA заздалегідь відкриває нове
  і перемикається на нього (стратегія *Overlap*) або відновлює сесію через handle (*Resume*).
- **Субтитри поверх усіх вікон**: 7 готових стилів (кіно, проєктор, хромакей для OBS…), шрифт, розмір,
  обведення, тінь, тло, оригінал над або під перекладом; вікно можна перетягнути й змінити колесом миші.
- **Плаваюча панель** завжди поверх вікон: напрямок, старт / стоп, пауза, голос, час до ротації, витрати API.
- **Віртуальний мікрофон**: голос перекладу (і за бажанням ваш живий голос) іде в мікрофон для Zoom / Meet / Webex
  через віртуальний кабель, тож співрозмовники чують переклад.
- **Збереження діалогу**: живий запис TXT і JSONL, а наприкінці HTML-таблиця, Markdown, SRT і CSV; за бажанням WAV.
- **Чотири способи підключення**: ключ Gemini API (AI Studio) або Google Cloud Agent Platform (колишній Vertex AI)
  через `gcloud`, JSON сервісного акаунта чи express-ключ, тобто можна працювати в межах кредитів Google Cloud.
- **Оцінка вартості** сесії й діалогу в USD за налаштовуваними тарифами.
- **Журнал і «Звіт для Claude»**: одна кнопка збирає діагностику з маскованими ключами.
- **Інтерфейс українською та англійською**, темна й світла теми.

## Швидкий старт

1. Завантажте `strila.exe` зі сторінки [Releases](../../releases) (або з артефактів останньої збірки в
   [Actions](../../actions)). Встановлення не потрібне.
2. Отримайте ключ на [aistudio.google.com/apikey](https://aistudio.google.com/apikey) (потрібен увімкнений billing).
3. Запустіть `strila.exe`, праворуч відкриється панель **Підключення**: вставте ключ і натисніть **Перевірити з'єднання**.
4. На панелі **Аудіо** виберіть джерело звуку і вихід для голосу перекладу.
5. Натисніть **Старт** або **F9**.

Детальна інструкція: [docs/uk/user-guide.md](docs/uk/user-guide.md).

## Документація

| Документ | Для кого |
|---|---|
| [Посібник користувача (UA)](docs/uk/user-guide.md) | встановлення, підключення, аудіо для Zoom / Meet / Webex, субтитри, діалоги, усунення проблем |
| [User guide (EN)](docs/en/user-guide.md) | the same in English |
| [Architecture (EN)](docs/architecture.md) | протокол Gemini Live, ротація сесій, потоки, формати даних |
| [Building from source (EN)](docs/building.md) | збирання з вихідного коду, CI, випуски |
| [Транскрипція, підсумки, озвучка (UA)](docs/uk/transcription.md) | файли й посилання, Gemini Transcribe 1, вичитка, підсумки в PDF, переклад і озвучка відео, глосарії, MQTT |
| [STRILA як сервіс (UA)](docs/uk/remote-service.md) | перекладачі-вузли в Zoom (Docker), панель керування з телефона на Cloudflare |
| [CHANGELOG](CHANGELOG.md) | історія версій |

## Гарячі клавіші

| Клавіша | Дія |
|---|---|
| F9 | старт / стоп |
| F8 | змінити напрямок перекладу |
| F10 | пауза |
| F11 | увімкнути / вимкнути голос |
| Ctrl+L | показати / сховати субтитри |
| Ctrl+S | зберегти налаштування |

## Збирання з коду

```bat
git clone https://github.com/yevheniikhan/strila.git
cd strila
build.bat
```

`build.bat` за потреби сам встановить Rust (GNU-збірка, Visual Studio не потрібна). Кожен push у репозиторій
автоматично збирає й тестує Windows-версію в GitHub Actions; тег `v*` створює реліз. Подробиці: [docs/building.md](docs/building.md).

## Приватність

Звук передається лише в Google (Gemini API або ваш проєкт Google Cloud). Ключі зберігаються в Диспетчері облікових
даних Windows, у журналах вони маскуються. Записи діалогу лишаються на вашому комп'ютері. Записуйте учасників
лише з їхньої згоди.

## Ліцензія

[MIT](LICENSE) © Yevhenii Khan (Євгеній Хань)

---

<a id="english"></a>
## English

**STRILA** (Smart Translation: Smart TRanslation In Live Audio) listens to a speaker (microphone, Zoom / Meet / Webex audio or an audio file), shows the original and the
translation side by side in real time, voices the translation, draws subtitles on top of every window and keeps
the whole dialogue.

**One-minute overview** (captions in Ukrainian with English subtitles): [animated GIF](docs/media/strila-overview.gif) ·
[MP4](docs/media/strila-overview.mp4).

![STRILA subtitles settings, light theme](docs/images/subtitles-light-en.png)

**Highlights**

- Live EN → UK and UK → EN (or any pair the model supports) with a translated voice; switch direction with **F8**.
- Gap-free long sessions: Gemini Live connections last about ten minutes, so STRILA opens the next one in advance
  (*Overlap*) or resumes with a session handle (*Resume*).
- Always-on-top subtitles with seven presets and full styling; a floating control panel with rotation timer and API cost.
- Virtual microphone: the translated voice (and optionally your live voice) goes into a microphone for Zoom / Meet /
  Webex through a virtual cable, so participants hear the translation.
- Dialogue saved live (TXT, JSONL) and exported to HTML, Markdown, SRT and CSV; optional WAV recordings.
- Gemini API key, or Google Cloud Agent Platform (formerly Vertex AI) via `gcloud`, a service account or an express key.
- Cost estimate in USD, a log with masked secrets and a one-click diagnostic report.
- Ukrainian and English interface, dark and light themes.

**Quick start**: download `strila.exe` from [Releases](../../releases), paste a key from
[aistudio.google.com/apikey](https://aistudio.google.com/apikey) into **Connection**, pick devices in **Audio**, press **F9**.

Full guide: [docs/en/user-guide.md](docs/en/user-guide.md). Licence: [MIT](LICENSE).
