@echo off
echo Building rs-dfu Debug (MTd_StaticDebug)...
cargo build --all --config "env.CFLAGS=\"/MTd\"" --config "env.CXXFLAGS=\"/MTd\""
if %ERRORLEVEL% EQU 0 (
    echo.
    echo Build successful!
    echo Output: target\debug\rs_dfu.lib
) else (
    echo.
    echo Build failed!
)
pause
