@echo off
rem First run: pick the game folder (native picker), fetch the runtimes the
rem package does not carry (Direct3D 12, DLSS, Streamline), build the shader
rem pack from the game copy when it is missing, and make bin\larp.exe.
rem Run it again to change the folder or to re-fetch them.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\configure.ps1" %*
pause
