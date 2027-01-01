# 段階B 調査と設計 — 統合ランチャーの Rust 移行

対象: Python 版ランチャー 1.8.18（コミット d9584c9 時点）。
根拠: コード（約 1.9 万行・`launcher/` 33 ファイル）・README・`docs/設計.md`・試験 739 件。
優先順位: 指示1 > [連携契約 v1](連携契約_v1.md)（確定）> 統合ランチャー専用仕様書 > 移行方針書。
この段階ではランチャーのコードを変えていない。

---

## 1. 調査（仕様書 §16 の 14 項目）

| # | 項目 | いまの作り（根拠） | 新ランチャーへの意味 |
|---|---|---|---|
| 1 | 画面・UI構成 | tkinter。ランチャーバー（常に最前面・枠なし）、設定画面（A+B 方式: 左の見出し／ツール一覧＋詳細／PC×ツール表／1つの保存）、起動中の窓（splash）、進み具合の窓、［詳細］（障害記録を読む）、版の窓、パスワード入力（`launcher/ui/*`、試験 `test_master_ui`・`test_ui_flows`・`test_bar_*` 計 90 件超） | 窓の種類は同じだけ要る。設定画面がいちばん大きい（2584 行） |
| 2 | バーの動作 | ボタン並び／7個以上で「選ぶ ▼」＋［開く］、状態の色、［ツール停止］［詳細］［設定］［終了］、起動時と使用中で置き場所を変える（中央・左下など）、手で動かしても固定しない、記憶（`bar.py`・`geometry.py`・`bar_positions.py`、`test_bar_geometry` 46 件） | **主画面の大きさだけで置いている。拡大率（DPI）・作業領域（タスクバー）・複数画面は見ていない** |
| 3 | 設定画面と保存 | 設定DB `%LOCALAPPDATA%\BusinessToolsLauncher\data\launcher.db`（SQLite、表 `tools`・`pc_settings`・`schema_meta`・`seeded_tools`、schema_version 2）。保存の前に `backup\launcher_*.db` を作る（`tool_registry.py`） | 同じファイルをそのまま読む（§4） |
| 4 | ツール登録・削除 | 設定画面の［＋ ツールを追加］・［参照］で起動ファイルを選ぶと、フォルダーからアプリID・表示名・ポート・画面の種類を推定（`tool_registry.probe_tool_folder`、`test_setting_hints`・`test_new_tools`）。配布先フォルダとツール管理マスタからも入る | 推定の規則（app.json・settings.json・README.txt の題名・pygame 判定など）を持ち越す |
| 5 | アプリID・表示名 | ツールの `config/app.json` などから読む。ランチャーは作らない。アプリIDが違っても起動ファイルの道で同じツールと見る場面がある（マスタ・更新の印） | 契約 §1 の値を使う。起動ファイルの道で照らし合わせる規則も持ち越す |
| 6 | 起動・終了 | 起動ファイル（bat/vbs/exe）を `cmd /d /s /c` または `wscript` で起動、道はいつも引用符で囲む（全角空白対策）。起動確認は ① ツールの入口（launcher_check.bat）② /api/health ③ 窓とプロセス ④ ポートだけ、の順。停止は ① 入口（launcher_stop.bat。連携契約の確定のときに契約 §6 の順番にした）② stop.bat ③ 停止 API ④ 窓を閉じる ⑤ PID（`app_manager.py`・`process_manager.py`、`test_app_manager` 75 件） | legacy はこの順番を写す。契約 v1 は EXE を直接起動して標準出力を読む |
| 7 | プロセス管理 | ツールのフォルダーから起動したプロセス＋起動したプロセスの子孫で「そのツール」を見分ける。記録した PID は**コマンドラインと起動時刻**で確かめてから使う。ランチャー自身と祖先は数えない（`desktop.py`・`process_manager.py`、`test_desktop_processes`・`test_self_protection`・`test_leftover`） | 名前だけで止めない規則（指示1）は、いまも守っている。そのまま写す |
| 8 | ブラウザー画面 | Edge/Chrome を**ツールごとの専用プロファイルのアプリウィンドウ**（`--app=URL --user-data-dir=…\browser\<app_id>`）で開き、その PID で閉じる。利用者のタブに触れない。Chromium 系が無ければ既定のブラウザー（閉じられないと知らせる）（`browser.py`、`test_browser`） | 同じ方式を写す。開くのは契約 §4 の確かめのあと |
| 9 | ヘルスチェック・ハートビート | 動いているツールを `health_poll_seconds`（既定 5 秒）ごとに確かめ、`health_failures_before_dead`（3 回）で「落ちた」。スリープ明けは猶予（`test_sleep`）。**アイドル終了はツール側の機能**（画面の心拍が途切れたらツールが自分で終わる）。ランチャーの「ハートビート」は、各 PC が `launcher_動作中\<PC名>.json` に1分ごとに書く「動いている・版」（1.8.18） | アイドル終了はランチャーに作らない（ツールの内部処理に入らない） |
| 10 | PC別設定・利用モード | `pc_settings`（ログの出力先・ツール管理マスタの場所・バーの位置2つ・「選ぶ ▼」にする数・選んでいるツール・**このPCのモード**）。「このPCのモード」は**自由記入の目印で、動きには使っていない**（表示と診断だけ）。PC ごとに出すツールはツール管理マスタの PC×ツール表 | `pc_settings` はキーと値のまま読む |
| 11 | ログ・エラー | ローカルのログ（日ごと）、共有フォルダーの「出来事の一覧」CSV（月ごと・PC ごと）、障害記録（なぜなぜ分析の形の txt）、ツールの出力のログ（大きくなったら退ける）。トークン・秘密は書かない（`trace.py`・`logging_utils.py`、`test_trace` 33 件・`test_record_viewer` 19 件） | 書式をそのまま写す（現場は既存の CSV を Excel で見ている前提） |
| 12 | 8ツールとの連携設定 | いまの登録は「起動ファイル・起動引数・ポート・画面の種類・止め方」。8ツールのうち all-tools などは launcher_check.bat / launcher_stop.bat を置いている。8ツール以外に 9 ツール（CoilCalculator・run-run-panic・photo-cleaner・Coil_Packaging-Specifications・Ainputcollect・Display-file-list・excel-format-converter・accdb_converter・neon-coil-zero-）も扱う | 登録に「契約の版（1 / legacy）・モード」を足す（§4.2） |
| 13 | GitHub Actions・配布 | ランチャー本体のビルドは無い（Python のまま配る）。Actions は段階Aで足した契約確認（windows-latest）だけ。配布は共有フォルダーに置いて各 PC の `Start.vbs` から起動。配布先フォルダ（`distribution\settings.json`・`password.json`）、ツール管理マスタ（共有の SQLite）、更新のため全PCで止める、ランチャー自身の更新と自動の起動し直し | Rust 版の EXE を Actions で作る仕組みを新しく足す |
| 14 | 試験 | 739 件（Linux・Python 3.11/3.12/3.13 で実行。画面の試験は tkinter のある環境だけ）。不足: **契約 v1 の起動通知（JSON Lines）を読む試験が無い**、**Windows 実機で回す試験が契約確認だけ**、長時間常駐の試験が無い、複数画面・拡大率の試験が無い | Rust 版では「いまの試験の観点」を移し、不足分を足す（§6） |

---

## 2. 機能の一覧（維持 / 変更 / 廃止候補）

「維持」= 同じ動きを Rust 版で作る。「変更」= 契約 v1・指示1 のために動きを変える。「廃止候補」= 理由つきで、決めるのは利用者。
試験数は、その機能を確かめているいまの試験（Rust 版でも同じ観点を移す）。

| 機能 | 判定 | 理由・根拠 | いまの試験 |
|---|---|---|---|
| ランチャーバー（常に最前面・ボタン・状態の色） | 維持 | 仕様書 §10 | test_bar_geometry 46・test_bar_press 5 |
| 7個以上で「選ぶ ▼」＋［開く］ | 維持 | 1.8.4 | test_bar_select 5 |
| バーの位置（起動時と使用中の2つ・記憶・手で動かしても固定しない） | 維持＋変更 | 指示1 §10 追加。**拡大率・作業領域・複数画面に対応する**（いまは主画面の大きさだけ） | test_bar_geometry |
| ツールの登録・削除・起動ファイルの指定・推定（app.json 等） | 維持 | 仕様書 §10 | test_setting_hints 15・test_new_tools 10・test_twelve_tools 12 |
| 設定画面（A+B・PC×ツール表・1つの保存） | 維持 | 1.8.0 | test_master_ui 16・test_ui_flows 14 |
| 設定DB（launcher.db）・保存前の写し | 維持 | §4 | test_tool_registry 57 |
| 登録に「契約の版・モード・desktop/browser の道」 | 変更（追加） | 契約 §2・仕様書 §11 | なし（足す） |
| legacy の起動（bat/vbs/exe/Python・引用符・共有フォルダー） | 維持 | 指示1（legacy を残す） | test_entry_command 14・test_exe_tools 17・test_mixed_tools 7 |
| legacy の起動確認（入口 → health → 窓 → ポート） | 維持 | 同上 | test_tool_entries 21・test_plain_web 6・test_port_follow 6 |
| legacy の停止（入口 → stop.bat → API → 窓 → PID） | 維持 | 同上。入口のあるツールは契約 §6 の順番（連携契約の確定のときに直した） | test_process_manager 17・test_leftover 8 |
| 契約 v1 の起動（EXE 直接・JSON Lines・ready/error・確かめてから開く） | 変更（追加） | 契約 §2〜§4 | contract/ の偽ツールで足す |
| 契約 v1 の停止（--stop → 0 で画面を閉じる・3 で残す・1 と 3 を分けて見せる） | 変更（追加） | 契約 §6・§8 | 同上 |
| 画面を手で閉じたら、残っていれば --stop | 変更（追加） | 契約 §6。**いまは知らせるだけで --stop しない**（`_watch_browser`） | なし（足す） |
| 固定ポート | 変更 | legacy の行にだけ残す。契約 v1 の行では使わない（指示1） | test_port_follow |
| 専用プロファイルのブラウザー画面 | 維持 | 仕様書 §8-1 | test_browser 9 |
| 動いているツールを前に出す | 維持 | 指示1 §10 追加 | test_app_manager |
| 動いているツールの引き継ぎ（再起動時） | 維持＋変更 | 契約 v1 のツールは --status で引き継ぐ（契約 §7） | test_app_manager・test_resilience 14 |
| 二重起動防止（ランチャー自身・ツール） | 維持 | 仕様書 §10 | test_single_instance 21・test_old_location 14 |
| ヘルスチェック・落ちたことに気づく・スリープ明けの猶予 | 維持 | 仕様書 §10 | test_sleep 8・test_resilience |
| ハートビート（各 PC の「動いている・版」） | 維持 | 1.8.18 | test_launcher_update |
| アイドル終了 | 対象外 | ツール側の機能。ランチャーには無い（仕様書 §10 の例は確認対象） | — |
| 管理者パスワード（既定あり・pbkdf2_sha256 20万回・password.json） | 維持 | 同じファイルを読む（§4） | test_distribution 74 の一部 |
| 配布先フォルダと配布設定（settings.json・相対パス・その PC の設定が優先） | 維持 | 指示1 §10 追加 | test_distribution 74 |
| ツール管理マスタ（共有 SQLite・PC×ツール・%DESKTOP% 置き換え） | 維持 | 指示1 §10 追加 | test_tool_master 31 |
| 更新のため全PCで止める（印・返事・強制終了・3時間の外し忘れ） | 維持 | 指示1 §10 追加 | test_maintenance 18・test_update_flows 6 |
| ランチャー自身の更新と自動の起動し直し（待ち番） | 維持＋変更 | 待ち番は Python のスクリプト。**最終成果物に Python を残さない**ので Rust の小さな EXE にする | test_launcher_update 26 |
| 障害記録・出来事の一覧・なぜなぜ分析・［詳細］で読む | 維持 | 指示1 §10 追加。書式は同じ | test_trace 33・test_record_viewer 19 |
| 起動・停止の進み具合の窓 | 維持 | 1.6.0 | test_startup_progress 12 |
| 起動中の窓（splash）・部品が足りないときの知らせ | 維持 | 1.7.7 | test_boot 9・test_launcher_parts 4 |
| 版の確かめ（ランチャー・各ツール） | 維持 | 1.7.4 | test_version_info 14 |
| 共有フォルダーからの起動 | 維持 | 指示1 §10 追加。`cd /d` の start.bat を見分けて知らせる（1.8.18） | test_entry_command |
| このPCのモード（自由記入の目印） | 維持（廃止候補にもできる） | 動きに使っていない。残す費用は小さいので維持を推奨 | — |
| `start_debug.bat --check`（診断の一覧） | 変更 | Python の入口なので、Rust 版では `launcher.exe --check` にする | test_boot の一部 |
| ブラウザー版のランチャー自身 | 作らない | 仕様書 §4・指示1 | — |
| 旧方式（legacy）の廃止 | 今回はしない | 指示1: 登録中のツールに legacy が無くなり、利用者が合意してから検討 | — |

**廃止を勧める機能は無い。**

---

## 3. UI の方式 — 推奨: Rust ネイティブ（Win32 を直接 ＋ Slint で画面を描く）

| 判断の基準 | Tauri（WebView2） | ネイティブ（Win32 + Slint） |
|---|---|---|
| 常駐バーの位置・前面表示 | 窓は作れるが、最前面・枠なし・タスクバーに出さない等は Win32 を別に呼ぶことになる | `windows` クレートで HWND を直接扱える（いまの tkinter + ctypes と同じ考え方） |
| 窓の制御（ツールの窓を前に出す・閉じる） | どちらも Win32 API（EnumWindows・SetForegroundWindow 等）を呼ぶ。差は無い | 同左 |
| 複数画面と拡大率 | WebView2 は拡大率に追従する。窓の置き場所は自前で計算 | Per-Monitor DPI v2 を宣言し、モニターごとの作業領域で置く（いまより良くなる） |
| メモリ | WebView2 のプロセス群で 1 窓あたり数十〜100MB 超（常駐バー＋設定画面で増える） | 数十 MB 程度の見込み（常駐に向く） |
| **WebView2 が無い PC** | **起動できない**（Windows 10 の一部の PC では入っていないことがある。いまのランチャーにも、Tauri のツールが起動しないときに「WebView2 ランタイムが入っているか」を確かめる案内がある: `app_manager._report_app_failure`） | 依存しない |
| 共有フォルダーからの起動 | WebView2 のユーザーデータを書く場所を共有フォルダーの外に指定する必要がある | 1つの EXE。書く先は `%LOCALAPPDATA%` だけ |
| HTML/CSS/JS の再利用 | ランチャーには再利用できる HTML が無い（tkinter）ので利点にならない | — |

**推奨: ネイティブ。** 決め手は「WebView2 が無い PC でも動く」と「常駐の軽さ」。
窓の制御は `windows` クレート（Microsoft 公式）、画面の描画は Slint（ソフトウェア描画あり・GPU の弱い PC でも描ける）。

**確かめていないこと（段階C5 の最初に小さな試作で確かめる）**
- Slint での日本語入力（IME）と日本語フォント（Yu Gothic / Meiryo）
- 枠なし・最前面・タスクバーに出さないバーを、Slint の窓で作れるか（だめなら、バーだけ Win32 で直接描く）
- Slint の使用許諾（ロイヤリティフリー許諾でデスクトップ配布できる前提。利用者側で確認が要る）
- 試作がだめなときの代わり: バーと設定画面を Win32 の標準部品（`windows` クレート）で作る。工数は増えるが依存はさらに減る

---

## 4. データをそのまま読む方法と戻し方

### 4.1 そのまま読むもの（形を変えない）

| データ | 場所 | 読み方 | 書き方 |
|---|---|---|---|
| 設定DB | `%LOCALAPPDATA%\BusinessToolsLauncher\data\launcher.db` | rusqlite（SQLite 同梱）で同じ表を読む。列は**名前で**読む | 列を**足すだけ**（消さない・意味を変えない）。保存前に `backup\launcher_*.db` を作る（いまと同じ・最新 N 個） |
| 管理者パスワード | `<ランチャー>\distribution\password.json` | 同じ形式（pbkdf2_sha256・20万回・salt/hash の16進）で確かめる。無ければ既定 （値は書きません） | 同じ形式で書く |
| 配布先フォルダ | `<ランチャー>\distribution\settings.json` | 同じ項目（`EXPORT_FIELDS`）を読む。**知らない項目は読み飛ばす**（旧版もそうしている） | 足す項目は旧版が読み飛ばす名前にする |
| ツール管理マスタ | 共有フォルダーの `launcher_ツール管理マスタ.sqlite3`（schema 3） | 列は名前で読む | 列を足すだけ。旧版は［保存］で**挙げた列だけ** UPDATE するので、足した列の値は消えない（確かめ済み: `tool_master._write_tool`） |
| 各 PC の「動いている」 | `<マスタのフォルダー>\launcher_動作中\<PC名>.json` | 同じ形 | 同じ形（版の欄に Rust 版の版を書く） |
| 実行中の記録・ロック | `%LOCALAPPDATA%\…\runtime\running.json`・`launcher.lock` | 同じ形で読む（引き継ぎ・二重起動防止で旧版と互いに見えるように） | 同じ形 |
| ログ・出来事・障害記録 | ローカルと共有の `Log\launcher` | 書くだけ | 同じ書式・同じファイル名の決まり |

### 4.2 足す列（設定DB `tools` とマスタ `tools`）

| 列 | 値 | 旧版から見ると |
|---|---|---|
| `contract` | `legacy`（既定）/ `1` | 無視される |
| `launch_mode` | `desktop` / `browser` | 無視される |
| `desktop_path` / `browser_path` | 別 EXE のツール用（空なら `start_command`） | 無視される |

- 契約 v1 の行でも `start_command`（EXE の道）と `start_args`（ブラウザー版なら `--browser`）を**旧版が読める形で入れておく**。旧版へ戻したとき、旧版は legacy と同じに EXE を起動し、ツールは管理下でない動き（自分でブラウザーを開く）になる。launcher_check.bat があれば URL も拾える（段階Aで確かめ済み）。
- 契約 v1 の行の `port` は 0。

### 4.3 気をつける点（確かめ済み）
- 旧版は起動するたびに設定DBの `schema_version` を 2、マスタの `schema_version` を 3 に**書き戻す**（`INSERT OR REPLACE`）。新版は**版番号ではなく列の有無**で判断する。
- 旧版の保存（設定DB）は `INSERT … ON CONFLICT DO UPDATE SET` で**挙げた列だけ**更新するので、足した列は消えない（`tool_registry.save`）。
- 新旧を同じ PC で同時に動かさない（指示1 D）。ロックファイル `launcher.lock` は同じ場所・同じ形にして、互いに二重起動として止め合う。

### 4.4 戻し方（D の切り替えの前提）
1. 新版の初回起動で `launcher.db` を `backup\launcher_<日時>_before_rust.db` に写す（旧版の写しの決まりと同じ場所）。
2. 戻すときは、共有フォルダーの起動ファイルを旧版（`Start.vbs` → Python）に戻すだけ。設定DBは足した列が残っているが、旧版は読み飛ばす。
3. それでも合わないとき（想定外）は、写した DB を `launcher.db` に戻す。
4. 切り替えの前に、旧版へ戻せることを実機で確かめる（段階D の確認項目に入れる）。

---

## 5. 食い違いと推奨案（止めずに進められるもの・決めてほしいもの）

| # | どこ | 内容 | 推奨 |
|---|---|---|---|
| 1 | 仕様書 §10「ハートビート・アイドル終了」 | アイドル終了はランチャーに無い（ツール側の機能）。ランチャーのハートビートは各 PC の「動いている・版」 | ランチャーには作らない。ツールの内部処理に入らない（仕様書 §17） |
| 2 | 仕様書 §11 `pc_settings`（ツールごと） | いまの `pc_settings` は PC ごとのキーと値。ツールごとの PC 設定は、マスタの PC×ツール表 | いまの形のまま読む。仕様書の `pc_settings` は「PC ごとの設定＋マスタの PC×ツール表」と読む |
| 3 | 仕様書 §11 `version` | 設定に版を持っていない。版は動いているツールの答え（health / ready）と app.json から読む | 設定には保存しない（仕様書 §11-1 の「実行時情報は保存しない」と同じ考え） |
| 4 | 移行方針書「最終成果物に Python を残さない」 | ランチャー自身の更新の「待ち番」が Python のスクリプト | Rust の小さな EXE にする（C6） |
| 5 | 契約 §6「画面を手で閉じたら --stop」 | いまのランチャーは知らせるだけ | 新ランチャーで足す（C3）。Python 版は変えない（指示: 段階B はコードを変えない） |

いずれも契約 v1 とは食い違わないので、**止める項目は無い**。

---

## 6. Rust 版の構成と、段階C の進め方

```
launcher.exe（1つ）           常駐バー・設定画面・ツール管理
launcher-waiter.exe（小）      ランチャー自身の更新の待ち番（いまの restart_waiter.py）
crates/
  core/      設定DB・配布先フォルダ・パスワード・マスタ・ログ（画面なし） … C1
  legacy/    bat/vbs/exe/Python の起動・確認・停止（いまと同じ）       … C2
  contract/  契約 v1 の起動通知・--status・--stop・引き継ぎ           … C3
  browser/   専用プロファイルのアプリウィンドウ                       … C4
  ui/        バー・設定画面（Slint）・Win32 の窓の制御                  … C5
  fleet/     更新のため全PCで止める・自分の更新・配布                    … C6
```

- 段階ごとに、Windows の GitHub Actions でビルドと試験を回す（Linux でも core と contract の試験は回す）。
- 試験は、いまの 739 件の**観点**を一覧にして移す（数ではなく観点で合わせる）。足す試験: 契約 v1 の起動通知（偽ツール4種）、画面を手で閉じたときの --stop、旧版の DB を読む・戻す、長時間常駐、複数画面と拡大率。
- 新旧で同じ動きか比べる試験: 同じ設定DB・同じ偽ツールで、起動・停止・引き継ぎの結果（状態・記録）を比べる。

---

## 7. 確かめられていないこと
- UI の推奨（Slint）は、この環境で試作していない（§3 の 4 点）。
- WebView2 が無い現場 PC があるかどうか、何台かは分からない。
- 現場 PC の Windows の版・拡大率・画面の数は分からない（バーの置き場所の設計に使う。分かれば教えてほしい）。
- Rust のビルドは、この環境では試していない（ツールチェーンも未導入）。
