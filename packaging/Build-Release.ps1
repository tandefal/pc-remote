param(
    # Для Windows берётся из windows/Cargo.toml, для Android её нужно указать.
    [string]$Version = '',
    [ValidateSet('All', 'Windows', 'Android')]
    [string]$Platform = 'All',
    [string]$JdkPath = 'C:\Program Files\Java\jdk-17'
)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
if ($Platform -ne 'Android') {
    $cargoVersion = [regex]::Match((Get-Content -Raw (Join-Path $projectRoot 'windows\Cargo.toml')), '(?m)^version = "(.+?)"').Groups[1].Value
    if (!$Version) { $Version = $cargoVersion }
    if ($Version -ne $cargoVersion) { throw "В windows\Cargo.toml указана версия $cargoVersion. Сначала поставьте там $Version." }
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw 'Укажите версию X.Y.Z.' }
$signingDirectory = Join-Path $projectRoot 'artifacts\signing'
$signingConfig = Join-Path $signingDirectory 'credentials.xml'
$keyPath = Join-Path $signingDirectory 'pcremote-release.jks'
$releaseDirectory = Join-Path $projectRoot 'artifacts\release'
New-Item -ItemType Directory -Force $signingDirectory, $releaseDirectory | Out-Null
if ($Platform -ne 'Windows') {
    if (!(Test-Path $keyPath) -or !(Test-Path $signingConfig)) { throw 'Нет ключа подписи Android. Как его подключить, написано в README, раздел «Релиз».' }
}
if ($Platform -ne 'Android') {
    # Без Rust на компьютере сборка идёт в контейнере.
    $localRust = Get-Command cargo -ErrorAction SilentlyContinue
    if (!$localRust -and !(Get-Command docker -ErrorAction SilentlyContinue)) { throw 'Нужен Rust или Docker.' }
}
Push-Location $projectRoot
try {
    $assetPaths = @()
    if ($Platform -ne 'Android') {
        $target = 'x86_64-pc-windows-msvc'
        if ($localRust) {
            Push-Location windows
            try {
                & cargo build --release --locked --target $target
                if ($LASTEXITCODE -ne 0) { throw 'Ошибка сборки Windows.' }
                Copy-Item "target\$target\release\PCRemote.exe" $releaseDirectory -Force
            } finally { Pop-Location }
        } else {
            # Тома с компилятором, крейтами и MSVC SDK общие с другими проектами; каких нет, Docker создаст.
            & docker run --rm -v "${projectRoot}:/work" -w /work/windows -e CARGO_TARGET_DIR=/target `
                -v rust-rustup:/usr/local/rustup -v musichub-cargo:/usr/local/cargo/registry -v musichub-xwin:/root/.cache -v pc-remote-target:/target `
                messense/cargo-xwin:0.25.0 sh -c "rustup toolchain install stable --profile minimal -t $target && cargo +stable xwin build --release --locked --target $target && cp /target/$target/release/PCRemote.exe /work/artifacts/release/"
            if ($LASTEXITCODE -ne 0) { throw 'Ошибка сборки Windows.' }
        }
        $assetPaths += Join-Path $releaseDirectory 'PCRemote.exe'
    }
    if ($Platform -ne 'Windows') {
        $credential = Import-Clixml $signingConfig
        $env:PCREMOTE_KEYSTORE = $keyPath
        $env:PCREMOTE_STORE_PASSWORD = $credential.GetNetworkCredential().Password
        $env:PCREMOTE_KEY_PASSWORD = $env:PCREMOTE_STORE_PASSWORD
        $env:JAVA_HOME = $JdkPath
        Push-Location android
        try {
            & .\gradlew.bat --no-daemon :app:assembleRelease :app:lintRelease "-PreleaseVersion=$Version"
            if ($LASTEXITCODE -ne 0) { throw 'Ошибка сборки или lint Android.' }
        } finally { Pop-Location }
        Copy-Item android\app\build\outputs\apk\release\app-release.apk (Join-Path $releaseDirectory "PCRemote-Android-$Version.apk")
        $assetPaths += Join-Path $releaseDirectory "PCRemote-Android-$Version.apk"
    }
    $lines = $assetPaths | ForEach-Object { $hash = Get-FileHash -Algorithm SHA256 -LiteralPath $_; "$($hash.Hash.ToLowerInvariant())  $([IO.Path]::GetFileName($_))" }
    [IO.File]::WriteAllText((Join-Path $releaseDirectory "SHA256SUMS-$Version.txt"), ($lines -join "`n") + "`n")
    Write-Host "Готовые файлы: $releaseDirectory"
    if ($Platform -ne 'Android') { Write-Host "Тег релиза для Windows: v$Version. По нему программа узнаёт о новой версии." }
} finally {
    'PCREMOTE_KEYSTORE','PCREMOTE_STORE_PASSWORD','PCREMOTE_KEY_PASSWORD' | ForEach-Object { Remove-Item "Env:$_" -ErrorAction SilentlyContinue }
    Pop-Location
}
