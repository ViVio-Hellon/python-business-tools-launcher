' ===================================================================
'  業務ツール統合ランチャー 通常起動 (Rust 版・案C の下書き。C6)
'
'  **本番の Start.vbs ではありません。** 切り替え (段階D) までは、共有フォルダーの
'  Start.vbs はいまのまま (Python 版) です。これは試験用のフォルダーで確かめるための下書きです。
'
'  流れ (docs/段階C0_設計.md C0-2):
'   1. ローカルの app\current_local.txt (この PC だけ先に入れ替えたとき)、無ければホームの app\current.txt を読む。読めなければ 7 へ。"python" なら Python 版を起動
'   2. ローカルの app\<版>\ が manifest.txt と大きさで合えば 6 へ
'   3. ローカルの app\<版>.tmp-<番号>\ へ写す
'   4. 写した各ファイルの大きさを manifest.txt と比べる。合わなければ写しかけを消して 7 へ
'   5. <版>.tmp-<番号> を <版> に名前を変える
'   6. app\last_home.txt にホームを書き、launcher.exe --home "<ホーム>" で起動
'   7. 前の版 (ローカルの写し終えた版のうち最も新しいもの) を --home "<last_home>" --offline で起動。
'      1つも無ければ「共有フォルダーにつながりません」と出す
'  中身 (SHA-256) は launcher.exe が起動の最初に確かめる (VBScript には SHA-256 が無い)。
'
'  ローカルの領域は %LOCALAPPDATA%\BusinessToolsLauncher。環境変数
'  BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR があればそこ (Python 版と同じ。試験で使う)。
'  BTL_START_NO_DIALOG=1 なら、知らせを窓ではなく標準出力に出す (試験で使う)。
'
'  --- keep this file in CP932 (Shift-JIS) with CRLF line endings ---
' ===================================================================
Option Explicit

Dim fso, sh, home, localRoot, appLocal, version, target, exe
Set fso = CreateObject("Scripting.FileSystemObject")
Set sh = CreateObject("WScript.Shell")

home = fso.GetParentFolderName(WScript.ScriptFullName)
' app\ の中に置いた Start.vbs (段階D の入れ替え) なら、ホームはその上
If LCase(fso.GetFileName(home)) = "app" Then home = fso.GetParentFolderName(home)
localRoot = sh.ExpandEnvironmentStrings("%BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR%")
If localRoot = "%BUSINESS_TOOLS_LAUNCHER_LOCAL_DIR%" Or localRoot = "" Then
    localRoot = sh.ExpandEnvironmentStrings("%LOCALAPPDATA%") & "\BusinessToolsLauncher"
End If
appLocal = localRoot & "\app"

' この PC だけ先に入れ替えたとき (段階D): ローカルの current_local.txt が共有の current.txt より優先
version = ReadFirstLine(appLocal & "\current_local.txt")
If version = "" Then version = ReadFirstLine(home & "\app\current.txt")
If version = "" Then
    StartOffline "current.txt を読めません"
ElseIf LCase(version) = "python" Then
    sh.Run "pythonw """ & home & "\launcher.py""", 1, False
    WScript.Quit 0
ElseIf Not ValidVersion(version) Then
    StartOffline "current.txt の版の名前が正しくありません"
Else
    target = appLocal & "\" & version
    If Not SizesMatch(target) Then
        If Not CopyVersion(home & "\app\" & version, target) Then
            StartOffline version & " を写せません"
        End If
    End If
    MakeFolders appLocal
    WriteUtf8 appLocal & "\last_home.txt", home
    sh.Run Quote(target & "\launcher.exe") & " --home " & Quote(home), 1, False
    WScript.Quit 0
End If

' ---- 前の版で起動する -------------------------------------------------
Sub StartOffline(reason)
    Dim best, lastHome
    best = NewestComplete()
    If best = "" Then
        Notify "共有フォルダーにつながりません。" & vbCrLf & "(" & reason & "。この PC に前の版もありません)"
        WScript.Quit 3
    End If
    lastHome = ReadFirstLine(appLocal & "\last_home.txt")
    If lastHome = "" Then lastHome = home
    sh.Run Quote(appLocal & "\" & best & "\launcher.exe") & " --home " & Quote(lastHome) & " --offline", 1, False
    WScript.Quit 0
End Sub

Function NewestComplete()
    Dim f, best
    best = ""
    If fso.FolderExists(appLocal) Then
        For Each f In fso.GetFolder(appLocal).SubFolders
            If ValidVersion(f.Name) Then
                If SizesMatch(f.Path) Then
                    If best = "" Then
                        best = f.Name
                    ElseIf CompareVersions(f.Name, best) > 0 Then
                        best = f.Name
                    End If
                End If
            End If
        Next
    End If
    NewestComplete = best
End Function

' ---- 写す -------------------------------------------------------------
Function CopyVersion(source, target)
    Dim n, tmp, lines, i, cols, rel
    CopyVersion = False
    If Not fso.FileExists(source & "\manifest.txt") Then Exit Function
    MakeFolders appLocal
    n = 1
    Do While fso.FolderExists(target & ".tmp-" & n)
        n = n + 1
    Loop
    tmp = target & ".tmp-" & n
    On Error Resume Next
    lines = ManifestLines(source)
    For i = 0 To UBound(lines)
        cols = Split(lines(i), vbTab, 3)
        rel = Replace(cols(2), "/", "\")
        MakeFolders fso.GetParentFolderName(tmp & "\" & rel)
        fso.CopyFile source & "\" & rel, tmp & "\" & rel, True
        If Err.Number <> 0 Then
            Err.Clear
            On Error GoTo 0
            RemoveFolder tmp
            Exit Function
        End If
    Next
    fso.CopyFile source & "\manifest.txt", tmp & "\manifest.txt", True
    If Err.Number <> 0 Then
        Err.Clear
        On Error GoTo 0
        RemoveFolder tmp
        Exit Function
    End If
    On Error GoTo 0
    If Not SizesMatch(tmp) Then
        RemoveFolder tmp
        Exit Function
    End If
    If fso.FolderExists(target) Then RemoveFolder target
    On Error Resume Next
    fso.MoveFolder tmp, target
    If Err.Number <> 0 Then
        Err.Clear
        On Error GoTo 0
        RemoveFolder tmp
        Exit Function
    End If
    On Error GoTo 0
    CopyVersion = True
End Function

' manifest.txt のファイル名と大きさが全部合うか
Function SizesMatch(folder)
    Dim lines, i, cols, path
    SizesMatch = False
    If Not fso.FileExists(folder & "\manifest.txt") Then Exit Function
    lines = ManifestLines(folder)
    If UBound(lines) < 0 Then Exit Function
    For i = 0 To UBound(lines)
        cols = Split(lines(i), vbTab, 3)
        If UBound(cols) <> 2 Then Exit Function
        path = folder & "\" & Replace(cols(2), "/", "\")
        If Not fso.FileExists(path) Then Exit Function
        If CStr(fso.GetFile(path).Size) <> cols(0) Then Exit Function
    Next
    SizesMatch = True
End Function

Function ManifestLines(folder)
    Dim text, all, i, out, count
    text = ReadUtf8(folder & "\manifest.txt")
    all = Split(Replace(text, vbCr, ""), vbLf)
    ReDim out(UBound(all))
    count = 0
    For i = 0 To UBound(all)
        If Trim(all(i)) <> "" Then
            out(count) = all(i)
            count = count + 1
        End If
    Next
    If count = 0 Then
        ManifestLines = Array()
    Else
        ReDim Preserve out(count - 1)
        ManifestLines = out
    End If
End Function

' ---- 小さな道具 ---------------------------------------------------------
Function ValidVersion(name)
    Dim re
    Set re = New RegExp
    re.Pattern = "^[A-Za-z0-9._-]{1,64}$"
    ValidVersion = re.Test(name) And InStr(name, "..") = 0 And InStr(name, ".tmp-") = 0
End Function

' 2.0.10 > 2.0.9 (数字は数として比べる)
Function CompareVersions(a, b)
    Dim x, y, i, l, r, n
    x = Split(Replace(Replace(a, "-", "."), "_", "."), ".")
    y = Split(Replace(Replace(b, "-", "."), "_", "."), ".")
    n = UBound(x)
    If UBound(y) > n Then n = UBound(y)
    For i = 0 To n
        l = "": r = ""
        If i <= UBound(x) Then l = x(i)
        If i <= UBound(y) Then r = y(i)
        If IsNumeric(l) And IsNumeric(r) And l <> "" And r <> "" Then
            If CDbl(l) > CDbl(r) Then CompareVersions = 1: Exit Function
            If CDbl(l) < CDbl(r) Then CompareVersions = -1: Exit Function
        ElseIf l <> r Then
            If l = "" Then CompareVersions = -1: Exit Function
            If r = "" Then CompareVersions = 1: Exit Function
            If l > r Then CompareVersions = 1 Else CompareVersions = -1
            Exit Function
        End If
    Next
    CompareVersions = 0
End Function

Function ReadUtf8(path)
    Dim st
    ReadUtf8 = ""
    If Not fso.FileExists(path) Then Exit Function
    On Error Resume Next
    Set st = CreateObject("ADODB.Stream")
    st.Type = 2
    st.Charset = "utf-8"
    st.Open
    st.LoadFromFile path
    ReadUtf8 = st.ReadText
    st.Close
    If Err.Number <> 0 Then ReadUtf8 = "": Err.Clear
    On Error GoTo 0
    If Len(ReadUtf8) > 0 Then
        If AscW(Left(ReadUtf8, 1)) = &HFEFF Then ReadUtf8 = Mid(ReadUtf8, 2)
    End If
End Function

Function ReadFirstLine(path)
    Dim lines, i
    ReadFirstLine = ""
    lines = Split(Replace(ReadUtf8(path), vbCr, ""), vbLf)
    For i = 0 To UBound(lines)
        If Trim(lines(i)) <> "" Then
            ReadFirstLine = Trim(lines(i))
            Exit Function
        End If
    Next
End Function

Sub WriteUtf8(path, text)
    Dim st
    On Error Resume Next
    Set st = CreateObject("ADODB.Stream")
    st.Type = 2
    st.Charset = "utf-8"
    st.Open
    st.WriteText text
    st.SaveToFile path, 2
    st.Close
    Err.Clear
    On Error GoTo 0
End Sub

Sub MakeFolders(path)
    If path = "" Then Exit Sub
    If fso.FolderExists(path) Then Exit Sub
    MakeFolders fso.GetParentFolderName(path)
    fso.CreateFolder path
End Sub

Sub RemoveFolder(path)
    On Error Resume Next
    If fso.FolderExists(path) Then fso.DeleteFolder path, True
    Err.Clear
    On Error GoTo 0
End Sub

Function Quote(text)
    Quote = """" & text & """"
End Function

Sub Notify(message)
    If sh.ExpandEnvironmentStrings("%BTL_START_NO_DIALOG%") = "1" Then
        WScript.Echo message
    Else
        MsgBox message, vbExclamation, "業務ツール統合ランチャー"
    End If
End Sub
