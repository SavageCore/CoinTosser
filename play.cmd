@echo off
rem Starts the game as remembered in options.ini (configure.cmd asks for
rem the game folder and Series once), running configure.cmd first when the
rem game is not set up yet.
rem Extra arguments go to the game (e.g. play.cmd -Intro keeps the intro video).
rem While the game is already running, a second play.cmd stops at once.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\play.ps1" %*
