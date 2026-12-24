@echo off
setlocal EnableExtensions
title Vira Translator Studio - Install AI Features
cd /d "%~dp0"

echo.
echo ============================================================
echo   VIRA TRANSLATOR STUDIO - Optional AI Installer
echo ============================================================
echo.
echo This installs PaddleOCR, PaddlePaddle and ONNX Runtime (LaMa inpainting)
echo and prepares the PP-OCRv6 OCR models.
echo The download can be large and may require several gigabytes
echo of temporary disk space and a stable internet connection.
echo.

if not exist "backend\.venv\Scripts\python.exe" (
    echo [X] Core environment not found.
    echo First run start.bat once to create the virtual environment.
    pause
    exit /b 1
)

echo Installing optional AI dependencies...
"backend\.venv\Scripts\python.exe" -m pip install --prefer-binary -r "backend\requirements-ai.txt"
if errorlevel 1 (
    echo.
    echo [X] AI dependency installation failed.
    echo Check your internet connection and available disk space.
    pause
    exit /b 1
)

echo.
echo Downloading PP-OCRv6 OCR models and LaMa inpainting model...
if not exist "%LOCALAPPDATA%\Vira Translator Studio\models" mkdir "%LOCALAPPDATA%\Vira Translator Studio\models"
"backend\.venv\Scripts\python.exe" "desktop\scripts\ai_fetch.py" --assets "backend\requirements-ai-assets.txt" --asset-dest "%LOCALAPPDATA%\Vira Translator Studio\models" > "%TEMP%\vira-ai-fetch.log" 2>&1
if errorlevel 1 (
    type "%TEMP%\vira-ai-fetch.log"
    echo.
    echo [X] AI model download failed.
    echo Check your internet connection and run install-ai.bat again.
    echo Already-downloaded files are kept and will resume.
    pause
    exit /b 1
)

echo.
echo Preparing the PP-OCRv6 OCR models and verifying the engine...
"backend\.venv\Scripts\python.exe" "backend\ai_warmup.py"
if errorlevel 1 (
    echo.
    echo [X] The OCR engine could not be prepared.
    echo Review the CHECK lines above, fix the problem, then run install-ai.bat again.
    echo Already-downloaded models and packages are kept.
    pause
    exit /b 1
)

echo.
echo [OK] Optional AI dependencies installed.
echo Restart Vira Translator Studio before using OCR or LaMa.
pause
