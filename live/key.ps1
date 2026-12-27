# Presses the media key for play and pause.
Add-Type -Namespace Live -Name Keys -MemberDefinition @'
[DllImport("user32.dll")]
public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
'@
[Live.Keys]::keybd_event(0xB3, 0, 0, [UIntPtr]::Zero)
[Live.Keys]::keybd_event(0xB3, 0, 2, [UIntPtr]::Zero)
