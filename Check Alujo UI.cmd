@echo off
setlocal
pushd "%~dp0"
if errorlevel 1 exit /b 1
if not exist "lab\target\release\alujo-ui-lab.exe" (
    echo Building the Alujo UI prototypes for first use. This may take several minutes.
    cargo build --locked --release --manifest-path lab\Cargo.toml -p alujo-ui-lab
    if errorlevel 1 goto failed
)
powershell.exe -NoProfile -STA -File "lab\ui-checks.ps1" %*
if errorlevel 1 goto failed
popd
exit /b 0
:failed
echo Could not start the checks. See lab\ui-checks.md for requirements.
popd
pause
exit /b 1
