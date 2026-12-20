@echo off
setlocal
set "app=%~dp0..\dist\stage-win"
if not exist "%app%\cocktail.manifest.sig" (
  echo Build a signed bundle first. See docs\signing.md.
  exit /b 78
)
set "COCKTAIL_WEB_ROOT=%app%\web"
"%app%\cocktail-control.exe" %*
exit /b %errorlevel%
