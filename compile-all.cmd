@echo off
rem Compiles every pipeline the engine is known to make (about 110,000) on
rem all CPU threads, then exits before the title starts. First play does
rem this anyway (blocking); run this after a driver update or after moving
rem the folder so the cache is warm before you play.
title Hustler - compile all pipelines
setlocal
set "HERE=%~dp0"
if not exist "%HERE%game-dir.txt" (
  echo Run configure.cmd first.
  pause
  exit /b 1
)
if not exist "%HERE%bin\render.pack" (
  echo bin\render.pack is missing, see README.md.
  pause
  exit /b 1
)
set /p LARP_GAME_DIR=<"%HERE%game-dir.txt"
set "LARP_DATA_DIR=%HERE%data"
set "LARP_CACHE_DIR=%HERE%cache"
set "LARP_PC_RENDER_COMPILE=%NUMBER_OF_PROCESSORS%"
if not exist "%HERE%cache" mkdir "%HERE%cache"
if not exist "%HERE%logs" mkdir "%HERE%logs"
cd /d "%HERE%"
echo Compiling all pipeline programs on %NUMBER_OF_PROCESSORS% CPU threads...
echo Log: "%HERE%logs\compile.log"
"%HERE%bin\larp.exe" > "%HERE%logs\compile.log" 2>&1
echo Compile ended with code %errorlevel%
pause
