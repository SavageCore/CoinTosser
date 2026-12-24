@echo off
title Hustler - No Low Addresses Fix
setlocal EnableExtensions
set "HERE=%~dp0"
rem Adapted from codyrainy-bit's NO-LOW-ADDRESSES-FIX.cmd in
rem hustler-by-cointoss (commit 9a27187). Ours differs in the target:
rem their runner is hustler.exe; ours plays through larp.exe (the game
rem copy with hustler_game.dll loaded, where render::space makes the
rem low-address reservation), so the mitigations are set for larp.exe
rem and, for compile-all runs, hustler.exe too. play.cmd applies the
rem same settings itself when none are recorded yet.
if /i "%~1"=="elevated" goto :elevated

net session >nul 2>&1
if errorlevel 1 (
  echo Asking for Administrator permission to fix the low-address error...
  powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath '%~f0' -ArgumentList 'elevated' -Verb RunAs"
  if errorlevel 1 (
    echo Could not get Administrator permission.
    echo Right-click no-low-addresses-fix.cmd and choose "Run as administrator".
    pause
  )
  exit /b
)

:elevated
cd /d "%HERE%"
echo ============================================================
echo  Hustler - "No low addresses" error fix
echo ============================================================
echo.
if not exist "%HERE%bin\larp.exe" (
  echo bin\larp.exe is missing. Run configure.cmd first.
  pause
  exit /b 1
)
tasklist /FI "IMAGENAME eq larp.exe" /NH 2>nul | findstr /I /C:"larp.exe" >nul
if not errorlevel 1 (
  echo The game is running. Close it first, then run this file again.
  pause
  exit /b 1
)

echo [1/2] Enabling Bottom-up ASLR and High-entropy ASLR for larp.exe...
powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-ProcessMitigation -Name 'larp.exe' -Enable BottomUp,HighEntropy" >nul
if errorlevel 1 (
  echo Could not change the Windows Exploit Protection setting.
  echo Run this file as Administrator and try again.
  pause
  exit /b 1
)
powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-ProcessMitigation -Name 'larp.exe' -Disable ForceRelocateImages" >nul 2>&1
if exist "%HERE%bin\hustler.exe" (
  powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-ProcessMitigation -Name 'hustler.exe' -Enable BottomUp,HighEntropy" >nul 2>&1
  powershell -NoProfile -ExecutionPolicy Bypass -Command "Set-ProcessMitigation -Name 'hustler.exe' -Disable ForceRelocateImages" >nul 2>&1
)

echo [2/2] Checking the setting...
powershell -NoProfile -ExecutionPolicy Bypass -Command "$a = Get-ProcessMitigation -Name 'larp.exe' | Select-Object -ExpandProperty Aslr; $a | Format-List | Out-String | Write-Output; if ($a.BottomUp.ToString() -ne 'ON' -or $a.HighEntropy.ToString() -ne 'ON') { exit 1 }"
if errorlevel 1 (
  echo.
  echo The ASLR setting did not turn on.
  echo Open Windows Security ^> App ^& browser control ^> Exploit protection ^> Program settings,
  echo add larp.exe, and turn ON "Randomize memory allocations ^(Bottom-up ASLR^)"
  echo and high-entropy ASLR.
  pause
  exit /b 1
)

echo.
echo Done. Low-address error fix is active for larp.exe.
echo Start the game with play.cmd.
echo If the error still appears, restart Windows and run this file once more.
echo.
pause
exit /b 0
