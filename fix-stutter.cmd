@echo off
title Hustler - Stutter Fix
setlocal EnableExtensions
set "HERE=%~dp0"
rem Adapted from codyrainy-bit's FIX-STUTTER.cmd in hustler-by-cointoss
rem (commit 9a27187). Ours differs in layout: the cache is cache\ beside
rem this file (not %LOCALAPPDATA%\Hustler) and the compile run is
rem bin\larp.exe, as in compile-all.cmd. play.cmd already turns Developer
rem Mode off at launch; this script is the full one-click version
rem (Developer Mode off, old pipeline markers aside, full recompile).
if /i "%~1"=="elevated" goto :elevated

net session >nul 2>&1
if errorlevel 1 (
  echo Asking for Administrator permission to turn off Windows Developer Mode...
  powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath '%~f0' -ArgumentList 'elevated' -Verb RunAs"
  if errorlevel 1 (
    echo Could not get Administrator permission.
    echo Right-click fix-stutter.cmd and choose "Run as administrator".
    pause
  )
  exit /b
)

:elevated
cd /d "%HERE%"
echo ============================================================
echo  Hustler - Automatic Stutter Fix
echo ============================================================
echo.
if not exist "%HERE%game-dir.txt" (
  echo game-dir.txt is missing. Run configure.cmd first.
  pause
  exit /b 1
)
if not exist "%HERE%bin\larp.exe" (
  echo bin\larp.exe is missing. Run configure.cmd first.
  pause
  exit /b 1
)
if not exist "%HERE%bin\render.pack" (
  echo bin\render.pack is missing. Run configure.cmd first.
  pause
  exit /b 1
)
tasklist /FI "IMAGENAME eq larp.exe" /NH 2>nul | findstr /I /C:"larp.exe" >nul
if not errorlevel 1 (
  echo The game is running. Close it first, then run this file again.
  pause
  exit /b 1
)

echo [1/4] Turning Windows Developer Mode OFF (needed for the shader cache)...
reg add "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock" /v AllowDevelopmentWithoutDevLicense /t REG_DWORD /d 0 /f >nul
if errorlevel 1 (
  echo Could not change the Developer Mode setting. Run this file as Administrator.
  pause
  exit /b 1
)
reg add "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock" /v AllowAllTrustedApps /t REG_DWORD /d 0 /f >nul
reg query "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock" /v AllowDevelopmentWithoutDevLicense 2>nul | findstr /I "0x0" >nul
if errorlevel 1 (
  echo Developer Mode setting was not cleared. Restart Windows and run this file again.
  pause
  exit /b 1
)
echo       Developer Mode is OFF.

echo [2/4] Moving old finished/ready pipeline cache files aside...
set "CACHE_PC=%HERE%cache\pipelines\pc"
set "CACHE_ROOT=%HERE%cache\pipelines"
set "STAMP="
for /f %%i in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "STAMP=%%i"
if not defined STAMP set "STAMP=backup"
set "BACKUP=%CACHE_ROOT%\moved-stutterfix-%STAMP%"
if not exist "%BACKUP%" mkdir "%BACKUP%" >nul 2>&1
set "MOVED=0"
if exist "%CACHE_PC%" (
  for %%F in ("%CACHE_PC%\finished-*.bin" "%CACHE_PC%\ready-*.bin") do (
    if exist "%%~fF" (
      move /Y "%%~fF" "%BACKUP%\" >nul
      if not errorlevel 1 (
        echo       Moved %%~nxF
        set "MOVED=1"
      )
    )
  )
)
for %%F in ("%CACHE_ROOT%\finished-*.bin" "%CACHE_ROOT%\ready-*.bin") do (
  if exist "%%~fF" (
    move /Y "%%~fF" "%BACKUP%\" >nul
    if not errorlevel 1 (
      echo       Moved %%~nxF
      set "MOVED=1"
    )
  )
)
if "%MOVED%"=="0" echo       No old finished/ready cache files were found.

echo [3/4] Rebuilding all graphics pipelines on all CPU threads...
echo       This can take several minutes ^(first time up to about 15 minutes^).
echo       Do NOT close this window while it runs.
echo.
for /f "delims==" %%v in ('set LARP_ 2^>nul') do set "%%v="
set /p LARP_GAME_DIR=<"%HERE%game-dir.txt"
set "LARP_DATA_DIR=%HERE%data"
set "LARP_CACHE_DIR=%HERE%cache"
set "LARP_NO_MODS=1"
set "LARP_DISPLAY_MODE=borderless"
set "LARP_FRAME_RATE=120"
set "LARP_DSTORAGE_CACHE_GB=15"
set "LARP_PC_RENDER_COMPILE=%NUMBER_OF_PROCESSORS%"
if not exist "%LARP_DATA_DIR%" mkdir "%LARP_DATA_DIR%"
if not exist "%LARP_CACHE_DIR%" mkdir "%LARP_CACHE_DIR%"
if not exist "%HERE%logs" mkdir "%HERE%logs"
"%HERE%bin\larp.exe" > "%HERE%logs\compile.log" 2>&1
set "CODE=%ERRORLEVEL%"
echo.
if not "%CODE%"=="0" (
  echo Pipeline preparation ended with code %CODE%.
  echo See "%HERE%logs\compile.log".
  pause
  exit /b %CODE%
)
findstr /I /C:"driver's own cache off=" "%HERE%logs\compile.log" 2>nul | findstr /I /C:"is off" >nul
if not errorlevel 1 (
  echo Warning: the log still says the Windows shader cache is off.
  echo Restart Windows and run fix-stutter.cmd again.
  pause
  exit /b 1
)

echo [4/4] Done.
echo       Developer Mode is OFF and the pipeline cache has been rebuilt.
echo       Start the game with play.cmd.
echo       Log: "%HERE%logs\compile.log"
echo.
pause
exit /b 0
