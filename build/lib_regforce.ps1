# Запись в защищённые ключи офлайн-реестра (владелец TrustedInstaller): привилегия SeRestorePrivilege
# и открытие ключа с REG_OPTION_BACKUP_RESTORE обходят ACL, права ключа при этом не меняются.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class RegForce {
  [DllImport("advapi32.dll", SetLastError = true)] static extern bool OpenProcessToken(IntPtr h, uint acc, out IntPtr tok);
  [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)] static extern bool LookupPrivilegeValue(string sys, string name, out long luid);
  [StructLayout(LayoutKind.Sequential, Pack = 4)] struct TP { public int Count; public long Luid; public int Attr; }
  [DllImport("advapi32.dll", SetLastError = true)] static extern bool AdjustTokenPrivileges(IntPtr tok, bool dis, ref TP n, int len, IntPtr p, IntPtr r);
  [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
  [DllImport("advapi32.dll", CharSet = CharSet.Unicode)] static extern int RegCreateKeyEx(UIntPtr hKey, string sub, int res, string cls, int opt, int sam, IntPtr sa, out UIntPtr key, out int disp);
  [DllImport("advapi32.dll", CharSet = CharSet.Unicode)] static extern int RegSetValueEx(UIntPtr hKey, string name, int res, int type, byte[] data, int len);
  [DllImport("advapi32.dll")] static extern int RegCloseKey(UIntPtr h);
  static readonly UIntPtr HKLM = new UIntPtr(0x80000002u);
  public static bool Enable(string priv) {
    IntPtr tok; long luid;
    if (!OpenProcessToken(GetCurrentProcess(), 0x28, out tok)) return false;
    if (!LookupPrivilegeValue(null, priv, out luid)) return false;
    TP tp = new TP { Count = 1, Luid = luid, Attr = 2 };
    return AdjustTokenPrivileges(tok, false, ref tp, 0, IntPtr.Zero, IntPtr.Zero) && Marshal.GetLastWin32Error() == 0;
  }
  // type: 1 REG_SZ, 2 REG_EXPAND_SZ, 4 REG_DWORD; name null = значение по умолчанию
  public static int Set(string sub, string name, int type, byte[] data) {
    UIntPtr k; int d;
    int r = RegCreateKeyEx(HKLM, sub, 0, null, 4, 0x20006, IntPtr.Zero, out k, out d);
    if (r != 0) return r;
    r = RegSetValueEx(k, name, 0, type, data, data.Length);
    RegCloseKey(k);
    return r;
  }
}
'@
if (-not ([RegForce]::Enable('SeRestorePrivilege') -and [RegForce]::Enable('SeBackupPrivilege'))) {
  throw 'SeRestorePrivilege недоступна: нужен запуск от администратора'
}

# $key в виде 'HKLM\zSOFT\...' (как у reg.exe); $name '' = значение по умолчанию
function ForceSet($key, $name, $kind, $val) {
  $sub = $key -replace '^HKLM\\', ''
  $n = if ($name -eq '') { [NullString]::Value } else { $name }
  switch ($kind) {
    'dword' { $t = 4; $b = [BitConverter]::GetBytes([uint32]$val) }
    'sz'    { $t = 1; $b = [Text.Encoding]::Unicode.GetBytes("$val`0") }
    'exp'   { $t = 2; $b = [Text.Encoding]::Unicode.GetBytes("$val`0") }
  }
  $r = [RegForce]::Set($sub, $n, $t, $b)
  if ($r -ne 0) { Write-Host "  force FAIL $r : $key [$name]" }
}
