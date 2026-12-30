# 在 Windows 上启动插件的程序，第一个参数是 checksums.txt，其余原样传给程序。
# 首次使用或更新后，先从 GitHub 下载程序，并核对随插件发布的校验值。
# 本文件以带 BOM 的 UTF-8 保存，否则 Windows PowerShell 5.1 会读错注释里的中文。

$ErrorActionPreference = 'Stop'
# 显示进度会使 Windows PowerShell 5.1 的下载慢很多。
$ProgressPreference = 'SilentlyContinue'
# -File 会把 --launch=app://a 这样的参数从冒号处拆开，因此从原始的命令行读取脚本之后的参数。
$raw = [Environment]::GetCommandLineArgs()
$start = [Array]::IndexOf($raw, '-File') + 1
$all = if ($start -gt 0 -and $raw.Length -gt $start + 1) { $raw[($start + 1)..($raw.Length - 1)] } else { $args }
$checksums, $rest = $all
# 内部使用的 --install 表示只下载，由列表命令在后台启动。
$command = @($rest)[0]
# Winc 的对话框从这些命令的输出读取列表。它最多等待约 10 秒，不显示错误信息，因此说明也作为一行列出。
$isList = $command -in 'devices', 'variants'

function Write-Note([string] $text) {
    # 控制台的编码不一定是 UTF-8。
    $bytes = [Text.Encoding]::UTF8.GetBytes(":`t$([char] 0x26A0) $text`n")
    $stdout = [Console]::OpenStandardOutput()
    $stdout.Write($bytes, 0, $bytes.Length)
    $stdout.Flush()
}

# 后台下载不随本进程结束。很快完成时返回 $true，否则告诉用户。
function Install-InBackground([string] $folder, [string] $program) {
    [void] (New-Item -ItemType Directory -Force -Path $folder)
    $installing = Join-Path $folder 'installing'
    $failed = Join-Path $folder 'failed'
    $id = if (Test-Path -LiteralPath $installing) { Get-Content -LiteralPath $installing -TotalCount 1 }
    if (-not $id -or -not (Get-Process -Id $id -ErrorAction SilentlyContinue)) {
        Remove-Item -LiteralPath $failed -Force -ErrorAction SilentlyContinue
        $arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" `"$checksums`" --install"
        $process = Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList $arguments
        Set-Content -LiteralPath $installing -Value $process.Id
    }
    for ($waited = 0; -not (Test-Path -LiteralPath $program); $waited++) {
        if (Test-Path -LiteralPath $failed) {
            Write-Note 'The Android plugin could not be downloaded. Open Logcat to see why.'
            return $false
        }
        if ($waited -ge 6) {
            Write-Note 'Downloading the Android plugin. Open this again in a minute.'
            return $false
        }
        Start-Sleep -Seconds 1
    }
    Remove-Item -LiteralPath $installing -Force -ErrorAction SilentlyContinue
    return $true
}

function Install-Program([string] $folder, [string] $program, [string] $archive, [string] $expected) {
    $version = $archive -replace '^winc-android-' -replace '-windows-.*$'
    $url = "https://github.com/loshine/winc-android/releases/download/v$version/$archive"
    $temp = Join-Path $folder "download.$PID"
    [void] (New-Item -ItemType Directory -Force -Path $temp)
    try {
        $file = Join-Path $temp $archive
        # 网络不通时，用户可以自行下载并放到这里。
        $manual = Join-Path $folder $archive
        if (Test-Path -LiteralPath $manual) {
            Move-Item -LiteralPath $manual -Destination $file
        } else {
            # 标准输出留给程序：Winc 会把它当作设备列表。
            [Console]::Error.WriteLine("Downloading the Android plugin $version for Windows`n$url")
            try {
                [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
                Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $file
            } catch {
                throw "$($_.Exception.Message)`n`nThe Android plugin could not be downloaded. Check your network and try again.`nYou can also download the file above in a browser and move it to:`n$folder"
            }
        }
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $expected) {
            throw 'The downloaded file is damaged or was modified. Try again.'
        }

        $unpacked = Join-Path $temp 'winc-android.exe'
        $source = [IO.File]::OpenRead($file)
        try {
            $gzip = New-Object IO.Compression.GZipStream($source, [IO.Compression.CompressionMode]::Decompress)
            $target = [IO.File]::Create($unpacked)
            try { $gzip.CopyTo($target) } finally { $target.Dispose() }
        } finally {
            $source.Dispose()
        }
        Move-Item -LiteralPath $unpacked -Destination $program -Force
        # 删除旧版本，正在运行的无法删除，留到下次更新。0.2 及更早的版本名为 logcat。
        Get-ChildItem -LiteralPath $folder | Where-Object { $_.Name -match '^(winc-android|logcat)-' -and $_.FullName -ne $program } |
            Remove-Item -Force -ErrorAction SilentlyContinue
        # 被强行结束的下载来不及清理。
        Get-ChildItem -LiteralPath $folder -Filter 'download.*' | Where-Object { $_.LastWriteTime -lt (Get-Date).AddHours(-1) } |
            Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item -Force -ErrorAction SilentlyContinue -LiteralPath (Join-Path $folder 'failed'), (Join-Path $folder 'installing')
    } finally {
        Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
    }
}

try {
    # 开发插件时直接使用 build.sh 编译的程序。
    $program = Join-Path $PSScriptRoot 'bin\winc-android-windows-x86_64.exe'
    if (-not (Test-Path -LiteralPath $program)) {
        $line = Get-Content -LiteralPath $checksums | Where-Object { $_ -like '*-windows-x86_64.exe.gz' }
        $expected, $archive = $line -split '\s+'
        $base = if ($env:WINC_ANDROID_HOME) { $env:WINC_ANDROID_HOME } else { Join-Path $env:APPDATA 'winc-android' }
        $folder = Join-Path $base 'bin'
        $program = Join-Path $folder ($archive -replace '\.gz$')
        if (-not (Test-Path -LiteralPath $program)) {
            if ($isList) {
                if (-not (Install-InBackground $folder $program)) { exit 0 }
            } else {
                Install-Program $folder $program $archive $expected
            }
        }
    }
} catch {
    if ($isList) {
        Write-Note (($_.Exception.Message -split "`n")[0])
        exit 0
    }
    [Console]::Error.WriteLine($_.Exception.Message)
    # 告诉等待后台下载的进程。
    if ($command -eq '--install') { Set-Content -LiteralPath (Join-Path $folder 'failed') -Value $_.Exception.Message }
    exit 1
}
if ($command -eq '--install') { exit 0 }
& $program @rest
exit $LASTEXITCODE
