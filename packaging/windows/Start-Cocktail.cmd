@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "ROOT=%~dp0"
cd /d "%ROOT%" || exit /b 1
if exist "%ROOT%web\index.html" set "COCKTAIL_WEB_ROOT=%ROOT%web"
if not defined COCKTAIL_DATA_DIR if not exist "data\" (
  mkdir "data" || exit /b 1
)

echo Cocktail Manager
echo Open http://127.0.0.1:11011 in your browser.
echo.
"%ROOT%cocktail-control.exe"
if errorlevel 1 pause
