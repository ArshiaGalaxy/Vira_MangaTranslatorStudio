@echo off
setlocal EnableExtensions
title Vira - Repair Python libraries

echo.
echo   Vira - Repair Python libraries
echo   ==============================
echo   This fixes "Database update failed / Couldn't import Django"
echo   without reinstalling or re-downloading anything.
echo   Your projects and AI packages are not touched.
echo.

REM Make sure the app is not holding the files open.
tasklist /fi "imagename eq vira.exe" 2>nul | find /i "vira.exe" >nul
if not errorlevel 1 (
  echo   [X] Vira is still running. Close it completely, then run this file again.
  echo.
  pause
  exit /b 1
)

REM Locate the bundled payload (python + wheels).
set "PAYLOAD="
for %%D in (
  "%LOCALAPPDATA%\Vira\payload"
  "%ProgramFiles%\Vira\payload"
  "%USERPROFILE%\Desktop\Vira\payload"
  "%~dp0payload"
  "%~dp0..\payload"
) do (
  if not defined PAYLOAD (
    if exist "%%~D\runtimes\python\python.exe" (
      if exist "%%~D\wheels" set "PAYLOAD=%%~D"
    )
  )
)

if not defined PAYLOAD (
  echo   [X] Could not find Vira's application files.
  echo       Put this file inside the Vira folder ^(next to payload^) and try again.
  echo.
  pause
  exit /b 1
)

set "SP=%LOCALAPPDATA%\Vira\site-packages"
if not exist "%SP%\." (
  echo   [X] Python libraries folder not found:
  echo       %SP%
  echo       Start Vira once so it creates the folder, then run this file again.
  echo.
  pause
  exit /b 1
)

echo   Found Vira at: %PAYLOAD%
echo   Repairing Django and friends ^(offline, from bundled files^)...
echo.

"%PAYLOAD%\runtimes\python\python.exe" -m pip install --no-index --find-links "%PAYLOAD%\wheels" --target "%SP%" --force-reinstall --upgrade --no-warn-script-location django djangorestframework django-cors-headers
if errorlevel 1 (
  echo.
  echo   [X] Repair failed. Please reinstall Vira with the full installer.
  echo.
  pause
  exit /b 1
)

echo.
echo   [OK] Done. Open Vira and press Start.
echo.
pause
