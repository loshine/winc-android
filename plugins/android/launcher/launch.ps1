# 在 Windows 上启动插件的程序，第一个参数是 checksums.txt，其余原样传给程序。
# 首次使用或更新后，先从 GitHub 下载程序，并核对随插件发布的校验值。
# 本文件以带 BOM 的 UTF-8 保存，否则 Windows PowerShell 5.1 会读错注释里的中文。

$ErrorActionPreference = 'Stop'
# 显示进度会使 Windows PowerShell 5.1 的下载慢很多。
$ProgressPreference = 'SilentlyContinue'
$checksums, $rest = $args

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
        if (-not (Test-Path -LiteralPath $program)) { Install-Program $folder $program $archive $expected }
    }
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
& $program @rest
exit $LASTEXITCODE
