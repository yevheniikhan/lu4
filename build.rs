//! Вбудовує в strila.exe піктограму (assets/strila.ico) і відомості про версію.
//! Потрібен компілятор ресурсів: rc.exe (MSVC, Windows SDK) або windres (MinGW).
//! Якщо його немає, збірка продовжується без піктограми файлу (вікно однаково має піктограму).
fn main() {
    println!("cargo:rerun-if-changed=assets/strila.ico");
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/strila.ico")
                .set("ProductName", "STRILA")
                .set("FileDescription", "STRILA: live speech translation")
                .set("CompanyName", "Yevhenii Khan")
                .set("LegalCopyright", "© 2026 Yevhenii Khan, MIT licence")
                .set("OriginalFilename", "strila.exe");
            if let Err(e) = res.compile() {
                println!("cargo:warning=STRILA: піктограму exe не вбудовано ({e}); потрібен rc.exe або windres");
            }
        }
    }
}
