<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-light.svg">
  <img src="assets/logo.svg" width="64" alt="STRILA logo">
</picture>

# STRILA

STRILA (Smart Translation) – програма для Windows, яка перекладає мовлення з англійської українською і назад
під час живої розмови. Назва – акронім від Smart TRanslation In Live Audio. Переклад робить модель Google
Gemini Live Translate; STRILA бере звук, передає його моделі, показує оригінал і переклад, озвучує переклад
і зберігає діалог.

*Live English ⇄ Ukrainian speech translation for Windows. [English below](#english).*

[![Анімація: як STRILA бере звук, перекладає його і показує субтитри](docs/media/strila-overview.gif)](docs/media/strila-overview.mp4)

Анімація вище коротко показує роботу програми; є також [версія MP4](docs/media/strila-overview.mp4) у кращій якості.

Поточна версія 0.7.1 beta. Програма в тестуванні, тож інтерфейс і формат налаштувань ще змінюються.

## Як це працює

Ви вибираєте, звідки STRILA бере звук: мікрофон, звук відеодзвінка чи браузера, звук усього комп'ютера або
файл. Програма вирівнює гучність і надсилає звук у Gemini Live Translate. Модель повертає текст оригіналу,
текст перекладу й голос перекладу. Голос звучить у навушниках або йде у віртуальний мікрофон, щоб його чули
учасники Zoom, Meet чи Webex. Текст видно в головному вікні двома колонками, а за бажанням і субтитрами поверх
усіх вікон.

Напрямок перекладу перемикається клавішею F8, тож одна програма обслуговує обидві сторони розмови. Одне
з'єднання з Gemini Live працює близько десяти хвилин, тому STRILA заздалегідь відкриває наступне й
перемикається без паузи. Довгі зустрічі можна вести без перерв.

![Головне вікно STRILA](docs/images/main-dark-uk.png)

## Встановлення

1. Завантажте зі сторінки [Releases](../../releases) встановлювач `…-setup.exe` (права адміністратора не
   потрібні) або архів `.zip`, який досить розпакувати.
2. Отримайте ключ Gemini API на [aistudio.google.com/apikey](https://aistudio.google.com/apikey); для
   Live Translate потрібен увімкнений billing. Замість ключа можна підключити проєкт Google Cloud (Agent
   Platform, колишній Vertex AI) через `gcloud`, JSON сервісного акаунта або express-ключ.
3. Запустіть `strila.exe`. На панелі «Підключення» вставте ключ і натисніть «Перевірити з'єднання».
4. На панелі «Аудіо» виберіть джерело звуку і пристрій для голосу перекладу.
5. Натисніть «Старт» або F9.

Докладно про кожен крок розповідає [посібник користувача](docs/uk/user-guide.md).

## Джерела звуку і що чути

Найпростіше джерело – мікрофон. Щоб перекладати співрозмовника у відеодзвінку, є три способи.

«Звук ПК, крім STRILA» записує все, що грають інші програми, але не власний голос перекладу. Оригінал і
переклад можуть звучати в тих самих навушниках, а переклад не потрапляє назад у розпізнавання. Поки звучить
переклад, STRILA стишує інші програми в мікшері Windows і підсилює запис рівно настільки ж, тож модель чує
оригінал на повному рівні. Потрібні Windows 11 або Windows 10 версії 2004 і новіші.

«Оригінал через STRILA» працює з віртуальним кабелем: програма-джерело грає в кабель, STRILA бере звук
звідти й відтворює його у ваші навушники без голосу мовця. Голос прибирає вбудована модель DeepFilterNet із
затримкою близько 30 мс; музика, оплески й звуки залу лишаються. Гучність голосу оригіналу, фону й перекладу
регулюється в «Мікшері» на панелі вгорі прямо під час розмови.

«Вихід (loopback)» записує все, що звучить на вибраному пристрої. Він підходить, коли голос перекладу
виводиться на інший пристрій.

Щоб розмовляти в обидва боки без перемикання F8, на панелі вгорі є кнопка «Моя відповідь» (F7). Її можна
натиснути й посеред розмови, коли ви слухаєте зустріч і хочете відповісти своєю мовою. STRILA відкриває другу сесію: пряма перекладає співрозмовника вам, зворотна в той самий час
перекладає ваш мікрофон протилежною мовою у віртуальний мікрофон VB-Audio Cable. Пряма сесія при цьому слухає
основний пристрій або звук програм, тож ваш переклад до неї не потрапляє. Вартість подвоюється.

## Субтитри, панель і діалог

Субтитри показуються поверх усіх вікон. Є сім готових стилів, зокрема для проєктора й хромакею в OBS; шрифт,
розмір, обведення, тінь і тло налаштовуються. Окрема плаваюча панель тримає під рукою старт і стоп, напрямок,
паузу, голос, час до наступного з'єднання і витрати API. Субтитри можна також транслювати через MQTT.

Діалог записується під час розмови у TXT і JSONL, а після завершення експортується в HTML, Markdown, SRT і CSV;
за бажанням зберігається і звук у WAV. Таймер запускає переклад у заданий час (одноразово, щодня або в робочі
дні) і зупиняє його через певний час чи о певній годині. Вартість сесії рахується в USD за тарифами, які
можна змінити.

## Записи: транскрипція, підсумки, озвучка

Окрема сторінка працює з готовими аудіо й відео, з файлу або за посиланням (YouTube та інші сайти через yt-dlp).
Gemini Transcribe 1 розшифровує запис із мітками часу й мовцями, Gemini 4 вичитує текст з урахуванням контексту
і за потреби перевіряє імена через Google Search, а потім складає короткий або докладний підсумок у TXT і PDF.
Запис можна перекласти й озвучити: нова доріжка накладається на відео, а під нею лишається фон без голосу
оригіналу, який відокремлює модель HT-Demucs. Глосарій термінів можна задати самому або зібрати пошуком Google.

Для перекладу відео є чотири сценарії, від безкоштовного до преміум: «Локально» (Whisper, TranslateGemma через
Ollama чи llama.cpp, локальний сервер озвучки), «Економ» (Gemini 3.5 Flash-Lite і 3.8 Flash-Lite TTS, ≈ USD 0.015
за хвилину), «Стандарт» (мовці, Gemini 4 Hydrogen з пошуком Google, голос на мовця) і «Преміум» (Gemini 4 Carbon,
перевірка глосарія перед перекладом, другий прохід редактора, нові голоси за описом голосів мовців оригіналу).
Перед перекладом з транскрипту складається глосарій термінів саме цього відео. Етапи обраного сценарію видно з
моделлю кожного етапу, а під час роботи кожен етап показує свій стан і прогрес. Межа витрат зупиняє завдання для
підтвердження, якщо оцінка її перевищує. В автоматичному режимі все йде без участі людини: глосарій перевіряє
модель, а перевищення межі витрат саме зупиняє завдання. Модель можна обрати для кожного етапу, а переліки моделей,
ціни й рекомендовані моделі оновлюються без нової версії програми: з каталогу в репозиторії й з переліку моделей
Gemini API для вашого ключа.

Розпізнавати можна й без хмари: моделі Whisper (типово large-v3-turbo-q8_0) працюють на вашому комп'ютері, і
звук нікуди не надсилається. Моделі завантажуються з репозиторію whisper.cpp на Hugging Face, перевіряються за
SHA-256, оновлюються й видаляються на тій самій сторінці.

Кнопка «Нарада» (Ctrl+Shift+R) записує зустріч без перекладу: співрозмовників у лівий канал, ваш мікрофон у правий.
Текст з'являється ще під час розмови (Gemini Transcribe Live або Whisper за фразами) у панелях і субтитрах, а після
зупинки з нього одразу складається підсумок з рішеннями й завданнями.

Допоміжні компоненти (ffmpeg, yt-dlp, моделі HT-Demucs і Whisper) STRILA завантажує сама з офіційних джерел із
перевіркою SHA-256. Там само можна перевірити оновлення самої програми й одним натисканням видалити все
завантажене; деінсталятор на запит прибирає ще й налаштування.

## Перекладачі для команди

STRILA може працювати як сервіс: вузли в Docker заходять у Zoom і перекладають у мовні канали, а керують ними
з телефона через панель на Cloudflare. Опис і налаштування: [STRILA як сервіс](docs/uk/remote-service.md).

## Гарячі клавіші

| Клавіша | Дія |
|---|---|
| F9 | старт / стоп |
| F7 | «Моя відповідь»: паралельно перекладати мій мікрофон |
| Ctrl+Shift+R | почати або зупинити запис наради |
| F8 | змінити напрямок перекладу |
| F10 | пауза |
| F11 | увімкнути / вимкнути голос |
| Ctrl+L | показати / сховати субтитри |
| Ctrl+S | зберегти налаштування |

## Приватність

Звук іде лише в Google: у Gemini API або у ваш проєкт Google Cloud (або лишається на комп'ютері з локальними
моделями). Ключі зберігаються в Диспетчері облікових даних Windows (запасний файл шифрується DPAPI) або лише в
пам'яті, маскуються в журналах і не передаються стороннім програмам і локальним серверам. Записи діалогів лишаються на вашому комп'ютері. Записуйте учасників
лише з їхньої згоди.

## Документація

- [Посібник користувача](docs/uk/user-guide.md) і [User guide](docs/en/user-guide.md): підключення, аудіо для
  Zoom, Meet і Webex, субтитри, діалоги, усунення проблем.
- [Транскрипція, підсумки, озвучка](docs/uk/transcription.md).
- [STRILA як сервіс](docs/uk/remote-service.md).
- [Architecture](docs/architecture.md) і [Building from source](docs/building.md).
- [CHANGELOG](CHANGELOG.md): історія версій.

## Збирання з коду

```bat
git clone https://github.com/yevheniikhan/strila.git
cd strila
build.bat
```

`build.bat` за потреби встановить Rust (GNU-інструментарій, Visual Studio не потрібна). Така збірка не містить
розділення на голос і фон для озвучки: ONNX Runtime, на якому воно працює, має готові бінарники лише для MSVC.
Офіційні збірки в GitHub Actions мають усе; тег `v*` створює реліз. Подробиці: [docs/building.md](docs/building.md).

## Ліцензія

[MIT](LICENSE) © Yevhenii Khan (Євгеній Хань). Шрифт Press Start 2P (схема етапів): SIL OFL 1.1,
[assets/fonts/OFL-PressStart2P.txt](assets/fonts/OFL-PressStart2P.txt).

---

<a id="english"></a>
## English

STRILA (Smart Translation) is a Windows program that translates speech between English and Ukrainian during a live
conversation. The name stands for Smart TRanslation In Live Audio. Google Gemini Live Translate does the translation;
STRILA takes the sound, sends it to the model, shows the original next to the translation, voices the translation and
keeps the dialogue.

The sound can come from a microphone, a video call or browser, the whole PC or a file. The translated voice plays in
your headphones or goes into a virtual microphone so that people in Zoom, Meet or Webex hear it. F8 switches the
direction, or both directions run at once in two parallel sessions: the other side is translated for you while your
microphone is translated into the opposite language for the virtual microphone. A Gemini Live connection lasts about ten minutes, and
STRILA opens the next one in advance, so long meetings run without gaps.

"PC sound except STRILA" records every other program but not the translated voice, ducks them while the translation
plays and boosts the recording by the same amount, so the model still hears the full original (Windows 11 or
Windows 10 2004+). "Original through STRILA" plays the source through STRILA with the speaker's voice removed by the
built-in DeepFilterNet model (about 30 ms delay), keeping music and room sound. The toolbar mixer sets the levels of
the original voice, the background and the translation during a session.

Recordings can also be recognised offline with Whisper models (large-v3-turbo-q8_0 by default), downloaded from the
whisper.cpp repository with SHA-256 checks and updated or removed on the same page. The Meeting button (Ctrl+Shift+R)
records a call without translation, the other side and your microphone on separate channels, and then makes a
transcript labelled "Others" and "Me" with a summary of decisions and action items.

Subtitles stay on top of every window and can also go out over MQTT. A timer starts and stops translation on a
schedule. A separate page transcribes, proofreads and summarises recordings, and can translate and dub a video over
its background with the original voice removed by HT-Demucs.
Video translation offers four scenarios from free to premium (Local with Whisper, TranslateGemma and a local speech
server; Economy; Standard; Premium with Gemini 4 Carbon, a glossary review pause and voices designed after the
original speakers), builds a glossary of the video's own terms first, shows every step with its model and live
progress, and pauses for confirmation above a spending limit. API keys live in Windows Credential Manager, a
DPAPI-encrypted file or memory only, and are never passed to other programs or local servers.

![STRILA subtitles settings, light theme](docs/images/subtitles-light-en.png)

To start, download the archive from [Releases](../../releases), paste a key from
[aistudio.google.com/apikey](https://aistudio.google.com/apikey) into Connection, pick devices in Audio and press F9.
The full guide is in [docs/en/user-guide.md](docs/en/user-guide.md). Licence: [MIT](LICENSE).
