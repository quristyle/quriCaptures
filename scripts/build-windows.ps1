# ---------------------------------------------------------------------------
# Windows 에서 배포본 한 벌을 만든다.
#
#   .\scripts\build-windows.ps1
#   .\scripts\build-windows.ps1 -Version 1.2.0
#
# CI 의 windows 잡(.github/workflows/release.yml)이 하는 일과 **같은 순서로**
# 같은 것을 만든다. 태그를 밀기 전에 손으로 확인하거나, CI 가 깨졌을 때
# 무엇이 다른지 가려내는 데 쓴다.
#
#   1. 도구 확인          cargo · 리눅스 교차 검사 타깃
#   2. 버전 박기          -Version 을 줬을 때만 (끝나면 되돌린다)
#   3. 빌드               cargo build --release
#   4. 테스트             cargo test --workspace
#   5. 반대편 타입 검사    우분투 쪽이 깨지지 않았는지
#   6. 묶기               dist\quriCapture-<버전>-windows-x64.zip
#
# ── 왜 PowerShell 인가 ─────────────────────────────────────
#
# 저장소의 다른 스크립트는 bash 다. 이것만 PowerShell 인 것은 **Windows 에
# 반드시 있기 때문**이다. Git Bash 는 깔려 있을 수도 아닐 수도 있는데,
# "배포본을 만드는 법" 이 그것에 매여 있으면 안 된다.
#
# 우분투 쪽 짝은 scripts/build-ubuntu.sh 다. 둘이 같은 차례로 같은 것을
# 만들고, 쓰는 옵션 이름도 맞춰 두었다.
# ---------------------------------------------------------------------------

[CmdletBinding()]
param(
    # 실행 파일과 zip 이름에 박을 버전. 생략하면 Cargo.toml 에 적힌 것.
    [string]$Version,
    # 테스트를 건너뛴다. 빌드만 빨리 보고 싶을 때.
    [switch]$SkipTests,
    # 우분투 쪽 타입 검사를 건너뛴다.
    [switch]$SkipCrossCheck,
    # zip 을 만들지 않는다. target\release 의 exe 만 보면 될 때.
    [switch]$SkipPackage
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# Windows PowerShell 5.1 의 `Get-Content`/`Set-Content` 는 BOM 이 없는
# 파일을 **ANSI 로 읽고 쓴다.** Cargo.toml 에는 한글 주석이 BOM 없는
# UTF-8 로 들어 있어서, 그대로 읽었다가 쓰면 주석이 깨지고 toml 파서가
# 거절한다. 실제로 그렇게 한 번 깨뜨렸다. .NET 으로 직접 다룬다.
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)

$Root = Split-Path -Parent $PSScriptRoot
$CargoToml = Join-Path $Root 'Cargo.toml'
$LinuxTarget = 'x86_64-unknown-linux-gnu'

# 넷이 **같은 폴더**에 있어야 한다. 서로를 자기 옆에서 찾는다
# (crates/qc-core/src/common/paths.rs 의 sibling_path).
$Bins = @('quriCapture', 'quriEditor', 'quriWatchdog', 'qc-capture-test')

function Step($n, $text) { Write-Host "`n[$n] $text" -ForegroundColor Cyan }
function Note($text)     { Write-Host "    $text" -ForegroundColor DarkGray }
function Ok($text)       { Write-Host "    $text" -ForegroundColor Green }

function Invoke-Checked($exe, $argv, $what) {
    & $exe @argv
    if ($LASTEXITCODE -ne 0) {
        throw "$what 에 실패했습니다 (종료 코드 $LASTEXITCODE)"
    }
}

# cargo 를 찾아 이 세션의 PATH 에 붙인다. 찾았으면 $true.
#
# **터미널을 연 뒤에 Rust 를 깔면 그 세션에는 cargo 가 없다.** 설치 프로그램은
# 레지스트리의 PATH 에 적어 두지만, 이미 떠 있는 프로세스의 환경은 그대로다.
# "터미널을 새로 여세요" 라고 말하고 끝낼 수도 있지만, 어디를 봐야 하는지
# 우리가 알고 있으면서 사람에게 떠넘길 이유가 없다.
#
# 레지스트리를 다시 읽는 것이 핵심이고, 표준 설치 자리는 그마저 실패했을
# 때의 안전망이다 (CARGO_HOME 을 옮겨 놓고 PATH 를 안 고친 경우).
function Resolve-Cargo {
    if (Get-Command cargo -ErrorAction SilentlyContinue) { return $true }

    $candidates = New-Object System.Collections.Generic.List[string]
    foreach ($scope in 'Machine', 'User') {
        $persisted = [Environment]::GetEnvironmentVariable('PATH', $scope)
        if ($persisted) { $candidates.AddRange([string[]]($persisted -split ';')) }
    }
    foreach ($home_ in $env:CARGO_HOME, "$env:USERPROFILE\.cargo") {
        if ($home_) { $candidates.Add((Join-Path $home_ 'bin')) }
    }

    $live = $env:PATH -split ';'
    foreach ($dir in $candidates) {
        if (-not $dir) { continue }
        if ($live -contains $dir) { continue }
        if (Test-Path (Join-Path $dir 'cargo.exe')) {
            $env:PATH = "$dir;$env:PATH"
            Note "cargo 를 $dir 에서 찾았습니다 (이 터미널의 PATH 에 없었습니다)"
            return $true
        }
    }
    return $false
}

# `$IsWindows` 는 PowerShell 7 에만 있다. Windows PowerShell 5.1 에서
# StrictMode 와 함께 쓰면 "정의되지 않은 변수" 로 터지므로, 둘 다에서
# 도는 길로 묻는다.
if ([System.Environment]::OSVersion.Platform -ne 'Win32NT') {
    throw '이 스크립트는 Windows 전용입니다. 우분투에서는 scripts/build-ubuntu.sh 를 쓰세요.'
}

Push-Location $Root
# 버전을 임시로 박았다면 **무슨 일이 있어도** 되돌린다. Ctrl+C 로 끊었을 때
# Cargo.toml 이 고쳐진 채 남으면, 다음에 커밋할 때 엉뚱한 줄이 섞인다.
#
# 글자가 아니라 **바이트를 통째로** 백업한다. 되돌릴 때 인코딩을 한 번 더
# 거치지 않으므로, 어떤 인코딩이 들어 있든 원래 파일 그대로가 돌아온다.
$CargoBackup = $null
$Failed = $false
try {

    # -----------------------------------------------------------------------
    Step 1 '도구 확인'

    if (-not (Resolve-Cargo)) {
        Write-Host ''
        Write-Host 'cargo 를 찾지 못했습니다. Rust 를 설치하세요.' -ForegroundColor Yellow
        Write-Host ''
        Write-Host '    winget install --id Rustlang.Rustup -e --source winget'
        Write-Host ''
        Write-Host '이미 깔았는데 이 메시지가 나온다면 설치 자리가 표준이 아닙니다.' -ForegroundColor DarkGray
        Write-Host 'cargo.exe 가 있는 폴더를 PATH 에 넣고 다시 실행하세요.' -ForegroundColor DarkGray
        throw 'cargo 없음'
    }
    Note (cargo -V)
    Note (rustc -V)

    if (-not $SkipCrossCheck) {
        $installed = rustup target list --installed
        if ($installed -notcontains $LinuxTarget) {
            Note "$LinuxTarget 타깃을 추가합니다"
            Invoke-Checked 'rustup' @('target', 'add', $LinuxTarget) '타깃 추가'
        }
    }

    # -----------------------------------------------------------------------
    Step 2 '버전'

    # `(\r?)` 가 핵심이다. git 의 autocrlf 가 켜진 PC 에서는 Cargo.toml 이
    # CRLF 로 놓이는데, .NET 의 `(?m)$` 는 `\n` 앞에서 맞으므로 그 앞의
    # `\r` 를 세어 주지 않으면 **버전 줄을 못 찾고도 조용히 넘어간다.**
    # 그러면 zip 이름만 새 버전이고 exe 는 옛 버전을 말하게 된다 —
    # 이 스크립트가 막으려던 바로 그 어긋남이다. 실제로 한 번 당했다.
    $VersionLine = [regex]'(?m)^version = "(.*)"(\r?)$'

    $tomlText = [System.IO.File]::ReadAllText($CargoToml, $Utf8NoBom)
    $found = $VersionLine.Match($tomlText)
    if (-not $found.Success) { throw 'Cargo.toml 에서 version 줄을 찾지 못했습니다' }
    $current = $found.Groups[1].Value

    if ($Version) {
        # 파일 이름만 버전을 따르고 `quriCapture --version` 은 옛 값을 말하면,
        # 사용자가 신고한 버전과 받은 파일이 어긋난다. CI 도 같은 일을 한다.
        $CargoBackup = Join-Path ([System.IO.Path]::GetTempPath()) `
                                 ("Cargo.toml." + [System.IO.Path]::GetRandomFileName())
        Copy-Item -LiteralPath $CargoToml -Destination $CargoBackup -Force

        # `$2` 로 줄 끝의 `\r` 를 있던 그대로 되돌려 놓는다 — 그 파일의
        # 줄 끝을 우리가 바꾸면 diff 가 통째로 뜬다.
        $patched = $VersionLine.Replace($tomlText, "version = `"$Version`"`$2", 1)
        [System.IO.File]::WriteAllText($CargoToml, $patched, $Utf8NoBom)

        # 정말로 바뀌었는지 되읽어 확인한다. 조용히 안 바뀌는 것이 이
        # 자리에서 가장 나쁜 결과다 — 빌드는 통과하고 산출물만 거짓말을 한다.
        $after = $VersionLine.Match(
            [System.IO.File]::ReadAllText($CargoToml, $Utf8NoBom)).Groups[1].Value
        if ($after -ne $Version) { throw "버전을 박지 못했습니다 (지금 '$after')" }
        Ok "$current → $Version (끝나면 되돌립니다)"
    } else {
        $Version = $current
        Note "Cargo.toml 의 $Version 을 씁니다 (-Version 으로 바꿀 수 있습니다)"
    }

    # -----------------------------------------------------------------------
    Step 3 '빌드 (release)'
    Invoke-Checked 'cargo' @('build', '--release') '빌드'

    foreach ($b in $Bins) {
        $p = Join-Path $Root "target\release\$b.exe"
        if (-not (Test-Path $p)) { throw "$b.exe 가 나오지 않았습니다" }
        $kb = [math]::Round((Get-Item $p).Length / 1KB)
        Ok ("{0,-18} {1,6} KB" -f "$b.exe", $kb)
    }

    # -----------------------------------------------------------------------
    if ($SkipTests) {
        Step 4 '테스트 — 건너뜀 (-SkipTests)'
    } else {
        Step 4 '테스트'
        # `--quiet` 를 줘도 cargo 는 크레이트마다 "running 0 tests" 를 찍어
        # 화면을 채운다. 숫자만 세어 보여 주고, 깨졌을 때만 전부 쏟는다.
        $out = & cargo test --workspace --quiet 2>&1
        if ($LASTEXITCODE -ne 0) {
            $out | ForEach-Object { Write-Host $_ }
            throw "테스트가 실패했습니다 (종료 코드 $LASTEXITCODE)"
        }
        $passed = 0
        $out | Select-String -Pattern 'test result: ok\. (\d+) passed' | ForEach-Object {
            $passed += [int]$_.Matches[0].Groups[1].Value
        }
        Ok "$passed 통과 / 0 실패"
    }

    # -----------------------------------------------------------------------
    if ($SkipCrossCheck) {
        Step 5 '우분투 쪽 타입 검사 — 건너뜀 (-SkipCrossCheck)'
    } else {
        Step 5 '우분투 쪽이 깨지지 않았는지'
        # 링크하지 않으므로 리눅스 링커가 없어도 된다. 한쪽에서 개발하면서
        # 반대쪽을 조용히 깨뜨리는 일이 이 저장소에서 이미 한 번 있었다.
        Invoke-Checked 'cargo' @(
            'check', '--quiet', '--workspace', '--all-targets', '--target', $LinuxTarget
        ) '우분투 타입 검사'
        Ok "통과 ($LinuxTarget)"
    }

    # -----------------------------------------------------------------------
    if ($SkipPackage) {
        Step 6 '묶기 — 건너뜀 (-SkipPackage)'
        Note "실행 파일은 target\release\ 에 있습니다"
    } else {
        Step 6 '묶기'

        $name  = "quriCapture-$Version-windows-x64"
        $stage = Join-Path $Root "target\stage\$name"
        $dist  = Join-Path $Root 'dist'

        if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
        New-Item -ItemType Directory -Force -Path $stage, $dist | Out-Null

        foreach ($b in $Bins) {
            Copy-Item (Join-Path $Root "target\release\$b.exe") $stage
        }
        # 압축을 풀자마자 무엇을 해야 하는지 알려 준다.
        Copy-Item (Join-Path $Root 'packaging\windows\README-배포.txt') `
                  (Join-Path $stage '설치.txt')

        $zip = Join-Path $dist "$name.zip"
        if (Test-Path $zip) { Remove-Item $zip -Force }
        Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip

        $mb = [math]::Round((Get-Item $zip).Length / 1MB, 2)
        Ok "dist\$name.zip  ($mb MB)"

        # 체크섬. CI 는 두 OS 산출물을 모은 뒤 한꺼번에 만들지만, 손으로
        # 만들 때도 받는 쪽에 알려 줄 값이 있어야 한다.
        $hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
        Ok "SHA256  $hash"
    }

    # -----------------------------------------------------------------------
    Write-Host "`n끝났습니다." -ForegroundColor Green
    if (-not $SkipPackage) {
        Write-Host "  zip 을 푼 PC 에서 Visual C++ 재배포 패키지 없이 실행됩니다" -ForegroundColor DarkGray
        Write-Host "  (.cargo/config.toml 의 +crt-static)" -ForegroundColor DarkGray
    }

} catch {
    # PowerShell 이 기본으로 찍는 오류 덩어리(CategoryInfo·
    # FullyQualifiedErrorId 에 메시지가 통째로 한 번 더 들어간다)는
    # 빌드가 왜 멈췄는지 읽는 데 보탬이 되지 않는다. 한 줄로 줄인다.
    Write-Host "`n실패: $($_.Exception.Message)" -ForegroundColor Red
    $Failed = $true
} finally {
    if ($CargoBackup -and (Test-Path $CargoBackup)) {
        Move-Item -LiteralPath $CargoBackup -Destination $CargoToml -Force
        Write-Host "`n    Cargo.toml 의 버전을 되돌렸습니다" -ForegroundColor DarkGray
    }
    Pop-Location
}

# 종료 코드를 남긴다. CI 나 다른 스크립트가 이 스크립트를 부를 수 있고,
# 그때 실패가 0 으로 돌아가면 조용히 넘어간다.
if ($Failed) { exit 1 }
