@echo off
chcp 65001 >nul
cd /d "%~dp0"
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
where cargo >nul 2>nul
if errorlevel 1 (
  echo Rust не знайдено. Встановлюю Rust ^(GNU-збірка, Visual Studio не потрібна^)...
  powershell -NoProfile -ExecutionPolicy Bypass -Command "Invoke-WebRequest https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-gnu/rustup-init.exe -OutFile $env:TEMP\rustup-init.exe"
  "%TEMP%\rustup-init.exe" -y --default-host x86_64-pc-windows-gnu --default-toolchain stable --profile default
  set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
)
echo Збираю STRILA ^(перший раз 3-8 хв^)...
cargo build --release
if errorlevel 1 (
  echo.
  echo Помилка збірки. Скопіюйте текст вище й надішліть Claude.
  pause
  exit /b 1
)
copy /y target\release\strila.exe strila.exe >nul
echo.
echo Готово: strila.exe
pause
