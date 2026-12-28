Set-Location 'G:\projects\maximus\v4'

rustup target add x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw 'MSVC target setup failed' }

$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --locked --release --target x86_64-pc-windows-msvc `
    -p impctl -p impd -p imp-import -p imp-tools -p impcon -p impcfg
if ($LASTEXITCODE -ne 0) { throw 'Release build failed' }

python .\scripts\package_release.py `
    .\target\x86_64-pc-windows-msvc\release `
    .\target\dist\imperator-windows.zip
if ($LASTEXITCODE -ne 0) { throw 'Release packaging failed' }