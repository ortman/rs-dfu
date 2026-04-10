@echo off
echo Building rs-dfu Release (MT_StaticRelease)...
cargo build --all --release --config "env.CFLAGS=\"/MT\"" --config "env.CXXFLAGS=\"/MT\""
if %ERRORLEVEL% EQU 0 (
    echo.
    echo Build successful!
    echo Output: target\release\rs_dfu.lib
) else (
    echo.
    echo Build failed!
)
pause
