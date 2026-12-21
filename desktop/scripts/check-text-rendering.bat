@echo off
setlocal EnableExtensions
title Vira - Text rendering check

echo.
echo   Vira - Text rendering check
echo   ===========================
echo   Copy the output below into your reply.
echo.

REM Find the bundled payload (same search as repair-core-env.bat).
set "PAYLOAD="
for %%D in (
  "%LOCALAPPDATA%\Vira\payload"
  "%ProgramFiles%\Vira\payload"
  "%USERPROFILE%\Desktop\Vira\payload"
  "%~dp0payload"
  "%~dp0..\payload"
) do (
  if not defined PAYLOAD (
    if exist "%%~D\runtimes\python\python.exe" set "PAYLOAD=%%~D"
  )
)

if not defined PAYLOAD (
  echo   [X] Could not find Vira's application files.
  echo       Put this file inside the Vira folder ^(next to payload^) and try again.
  echo.
  pause
  exit /b 1
)

echo   Vira files: %PAYLOAD%
echo   Site-packages: %LOCALAPPDATA%\Vira\site-packages
echo.
echo   ------------------ diagnostic output ------------------
"%PAYLOAD%\runtimes\python\python.exe" -c "import sys, PIL; from PIL import features; print(sys.version); print('PIL', PIL.__version__, PIL.__file__); print('raqm', features.check('raqm'), 'fribidi', features.check('fribidi'))"
echo   -------------------------------------------------------
echo.
pause
