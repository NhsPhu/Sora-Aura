<#
.SYNOPSIS
    Verifies PE security hardening, CRT static linking, path/PDB hygiene, and VERSIONINFO
    for all packaged Sora Aura Windows binaries (.exe and .dll).

.PARAMETER Dir
    Root staged directory containing bin\ and ext\ (or a flat directory of binaries).

.PARAMETER RequireSigned
    Fail if any binary does not have a valid Authenticode signature.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Dir,
    [switch]$RequireSigned
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $Dir)) {
    throw "Directory does not exist: $Dir"
}

$binaries = Get-ChildItem -Path $Dir -Recurse -File | Where-Object {
    $_.Extension -in @(".exe", ".dll")
}

if (-not $binaries -or @($binaries).Count -eq 0) {
    throw "No .exe or .dll binaries found under: $Dir"
}

$pyCode = @'
import struct
import sys

def rva_to_offset(rva, sections):
    for vaddr, vsize, raw_ptr, raw_size in sections:
        span = max(vsize, raw_size)
        if vaddr <= rva < vaddr + span:
            return raw_ptr + (rva - vaddr)
    return None

def inspect_pe(path):
    with open(path, "rb") as f:
        data = f.read()

    if data[:2] != b"MZ":
        return ["Not a valid PE/MZ file"]

    pe_off = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe_off:pe_off + 4] != b"PE\x00\x00":
        return ["Invalid PE signature"]

    coff_off = pe_off + 4
    machine, num_sections, _, _, _, opt_hdr_size, _ = struct.unpack_from("<HHIIIHH", data, coff_off)
    opt_off = coff_off + 20
    magic = struct.unpack_from("<H", data, opt_off)[0]
    if magic != 0x20B:
        return [f"Expected PE32+ (0x20B), got {hex(magic)}"]

    dll_chars = struct.unpack_from("<H", data, opt_off + 70)[0]
    num_rva_sizes = struct.unpack_from("<I", data, opt_off + 108)[0]
    data_dirs_off = opt_off + 112

    sections_off = opt_off + opt_hdr_size
    sections = []
    for i in range(num_sections):
        so = sections_off + i * 40
        vsize, vaddr, raw_size, raw_ptr = struct.unpack_from("<IIII", data, so + 8)
        sections.append((vaddr, vsize, raw_ptr, raw_size))

    errors = []

    # 1. Security flags: HIGHENTROPYVA (0x0020), DYNAMICBASE (0x0040), NXCOMPAT (0x0100), GUARD_CF (0x4000)
    required_flags = [
        (0x0020, "HIGHENTROPYVA"),
        (0x0040, "DYNAMICBASE"),
        (0x0100, "NXCOMPAT"),
        (0x4000, "GUARD_CF"),
    ]
    for mask, name in required_flags:
        if (dll_chars & mask) == 0:
            errors.append(f"Missing PE DllCharacteristics flag: {name} ({hex(mask)})")

    # 2. Import table check: forbid VCRUNTIME140*.dll and MSVCP140*.dll
    imports = []
    if num_rva_sizes > 1:
        imp_rva, imp_size = struct.unpack_from("<II", data, data_dirs_off + 8)
        if imp_rva != 0 and imp_size != 0:
            imp_off = rva_to_offset(imp_rva, sections)
            if imp_off is not None:
                while imp_off + 20 <= len(data):
                    orig_thunk, ts, fwd, name_rva, first_thunk = struct.unpack_from("<IIIII", data, imp_off)
                    if orig_thunk == 0 and ts == 0 and fwd == 0 and name_rva == 0 and first_thunk == 0:
                        break
                    name_off = rva_to_offset(name_rva, sections)
                    if name_off is not None:
                        end = data.find(b"\x00", name_off)
                        if end != -1:
                            dll_name = data[name_off:end].decode("ascii", errors="replace")
                            imports.append(dll_name)
                    imp_off += 20

    for dll in imports:
        up = dll.upper()
        if up.startswith("VCRUNTIME140") or up.startswith("MSVCP140"):
            errors.append(f"Forbidden dynamic MSVC CRT import found: {dll}")

    # 3. Debug directory check: forbid IMAGE_DEBUG_TYPE_CODEVIEW (type 2 = PDB path)
    if num_rva_sizes > 6:
        dbg_rva, dbg_size = struct.unpack_from("<II", data, data_dirs_off + 6 * 8)
        if dbg_rva != 0 and dbg_size != 0:
            dbg_off = rva_to_offset(dbg_rva, sections)
            if dbg_off is not None:
                count = dbg_size // 28
                for i in range(count):
                    entry_off = dbg_off + i * 28
                    if entry_off + 28 > len(data):
                        break
                    dbg_type = struct.unpack_from("<I", data, entry_off + 12)[0]
                    if dbg_type == 2:
                        errors.append("PE Debug Directory contains IMAGE_DEBUG_TYPE_CODEVIEW (PDB reference)")

    # 4. Hygiene check: forbid personal C:\Users\ paths and .pdb references
    lower_ascii = data.lower()
    for needle in (b"c:\\users\\", b".pdb"):
        if needle in lower_ascii:
            errors.append(f"Leaked path/debug string found (ASCII): {needle.decode('ascii')}")

    for needle_u16 in ("C:\\Users\\", "c:\\users\\", ".pdb", ".PDB"):
        if needle_u16.encode("utf-16-le") in data:
            errors.append(f"Leaked path/debug string found (UTF-16): {needle_u16}")

    return errors

if __name__ == "__main__":
    errs = inspect_pe(sys.argv[1])
    if errs:
        for e in errs:
            print("FAIL:", e)
        sys.exit(1)
    print("OK")
'@

$tmpPy = [System.IO.Path]::Combine([System.IO.Path]::GetTempPath(), "sora_verify_pe_$([System.Guid]::NewGuid().ToString('N')).py")
try {
    [System.IO.File]::WriteAllText($tmpPy, $pyCode, (New-Object System.Text.UTF8Encoding($false)))
    $failures = @()

    foreach ($bin in $binaries) {
        Write-Host ("Verifying {0} ({1:N2} MB)..." -f $bin.Name, ($bin.Length / 1MB))

        # 1. PE header, imports, security flags, path/PDB hygiene
        $peOut = & python $tmpPy $bin.FullName 2>&1
        if ($LASTEXITCODE -ne 0) {
            foreach ($line in $peOut) {
                $failures += "$($bin.Name): $line"
            }
        }

        # 2. VERSIONINFO check
        $vi = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($bin.FullName)
        if ($vi.ProductName -ne "Sora Aura") {
            $failures += "$($bin.Name): VERSIONINFO ProductName expected 'Sora Aura', got '$($vi.ProductName)'"
        }

        # 3. Optional Authenticode signature check
        if ($RequireSigned) {
            $sig = Get-AuthenticodeSignature -FilePath $bin.FullName
            if ($sig.Status -ne "Valid") {
                $failures += "$($bin.Name): Authenticode signature not valid (status=$($sig.Status))"
            }
        }
    }

    if ($failures.Count -gt 0) {
        Write-Host "`nBinary verification FAILED:" -ForegroundColor Red
        foreach ($f in $failures) {
            Write-Host "  - $f" -ForegroundColor Red
        }
        exit 1
    }

    Write-Host "`nAll $($binaries.Count) binaries passed PE hardening, CRT-static, hygiene, and VERSIONINFO checks." -ForegroundColor Green
} finally {
    if (Test-Path -LiteralPath $tmpPy) {
        Remove-Item -LiteralPath $tmpPy -Force -ErrorAction SilentlyContinue
    }
}
