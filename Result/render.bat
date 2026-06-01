@echo off
setlocal

:: Change to the folder containing this script (so paths are relative to it)
cd /d "%~dp0"

echo.
echo  ====================================================
echo   DemoMaker - Rendering demo_final.mp4
echo  ====================================================
echo.

:: Step 1: synthesise audio + stream video frames to ffmpeg
echo  [1/2] Rendering frames and generating audio.wav ...
demomaker.exe --render | ffmpeg -y ^
    -f rawvideo -pixel_format bgr0 -video_size 640x400 -framerate 30 ^
    -i pipe: ^
    -i audio.wav ^
    -c:v libx264 -crf 18 ^
    -c:a aac ^
    -pix_fmt yuv420p ^
    demo_final.mp4

if %ERRORLEVEL% neq 0 (
    echo.
    echo  ERROR: ffmpeg failed. Make sure ffmpeg is on your PATH.
    echo  Download: https://www.gyan.dev/ffmpeg/builds/
    pause
    exit /b 1
)

echo.
echo  [2/2] Done!  Output: %~dp0demo_final.mp4
echo.
pause
