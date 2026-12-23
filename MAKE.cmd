@echo off
setlocal
set "HERE=%~dp0"
set /p "GAME=Folder of your game (with game_scarlett_master.exe): "
set "GAME=%GAME:"=%"
if not exist "%GAME%\game_scarlett_master.exe" (
  echo There is no game_scarlett_master.exe in that folder.
  pause
  exit /b 1
)
"%HERE%bin\hustler.exe" pc-program "%GAME%\game_scarlett_master.exe" "%HERE%bin\larp.exe" "d137"
if errorlevel 1 (
  pause
  exit /b 1
)
>"%HERE%game-dir.txt" echo %GAME%
echo Done. Now see README.md.
pause
