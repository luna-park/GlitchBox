@echo off
setlocal DisableDelayedExpansion
set "video=%~f1"
if defined video if not exist "%video%" (
    echo Video not found: "%video%" 1>&2
    exit /b 1
)
pushd "%~dp0" || exit /b 1
cargo build --locked --release --bin studio --target-dir target
if errorlevel 1 goto failed
if defined video (
    start "" "target\release\studio.exe" "%video%"
) else (
    start "" "target\release\studio.exe"
)
if errorlevel 1 goto failed
popd
exit /b 0

:failed
popd
echo Could not build or start Max Headroom Effects. 1>&2
pause
exit /b 1
