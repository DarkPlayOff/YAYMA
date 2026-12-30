@echo off
setlocal
rem Fact-check: do Yandex Music servers negotiate post-quantum TLS key
rem exchange (X25519MLKEM768)? For each host: PQ-only offer (definitive:
rem success means PQ supported) and PQ+classic offer (shows the group the
rem server actually picks). Requires OpenSSL 3.5+ (ML-KEM groups).
rem A VPN/antivirus cutting connections shows up as TIMEOUT/FAIL, which is
rem different from a completed handshake with a classical group.

set "OPENSSL="
for %%P in ("C:\Program Files\Git\mingw64\bin\openssl.exe" "%LOCALAPPDATA%\Programs\Git\mingw64\bin\openssl.exe") do if exist %%~P set "OPENSSL=%%~P"
if not defined OPENSSL for /f "delims=" %%P in ('where openssl 2^>nul') do if not defined OPENSSL set "OPENSSL=%%P"
if not defined OPENSSL (
    echo openssl.exe not found. Install Git for Windows or OpenSSL 3.5+ and retry.
    exit /b 1
)
echo Using %OPENSSL%
call "%OPENSSL%" version
echo.

call :check api.music.yandex.net 443 X25519MLKEM768 PQ-only
call :check api.music.yandex.net 443 X25519MLKEM768:X25519 PQ-plus-classic
call :check api.music.yandex.ru 443 X25519MLKEM768 PQ-only
call :check api.music.yandex.ru 443 X25519MLKEM768:X25519 PQ-plus-classic
call :check ynison.music.yandex.ru 443 X25519MLKEM768 PQ-only
call :check ynison.music.yandex.ru 443 X25519MLKEM768:X25519 PQ-plus-classic
call :check avatars.mds.yandex.net 443 X25519MLKEM768 PQ-only
call :check avatars.mds.yandex.net 443 X25519MLKEM768:X25519 PQ-plus-classic

echo Done. PQ-only success = server supports ML-KEM.
echo Mixed offer with "Peer Temp Key: X25519" = server ignored PQ, picked classic.
exit /b 0

:check
set "HOST=%~1"
set "PORT=%~2"
set "GROUPS=%~3"
echo === %HOST%:%PORT% groups=%GROUPS% (%~4)
powershell -NoProfile -Command "$psi=[Diagnostics.ProcessStartInfo]::new(); $psi.FileName='%OPENSSL%'; $psi.Arguments='s_client -connect %HOST%:%PORT% -servername %HOST% -tls1_3 -groups %GROUPS% -brief'; $psi.RedirectStandardInput=$true; $psi.RedirectStandardOutput=$true; $psi.RedirectStandardError=$true; $psi.UseShellExecute=$false; $p=[Diagnostics.Process]::Start($psi); try { $p.StandardInput.WriteLine('Q'); $p.StandardInput.Close() } catch {}; if (-not $p.WaitForExit(15000)) { try { $p.Kill() } catch {}; Write-Host 'RESULT: TIMEOUT after 15s (connection cut or dropped)' } else { $out=$p.StandardOutput.ReadToEnd(); $err=$p.StandardError.ReadToEnd(); Write-Host $out; if ($err) { Write-Host $err } }"
echo.
exit /b
