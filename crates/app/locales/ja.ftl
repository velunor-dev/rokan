language-name = 日本語

hosts-count =
    { $n ->
       *[other] ホスト { $n } 台
    }

time-just-now = たった今
time-minutes-ago =
    { $n ->
       *[other] { $n } 分前
    }
time-hours-ago =
    { $n ->
       *[other] { $n } 時間前
    }
time-today = 今日 { $time }
time-tomorrow = 明日 { $time }
time-yesterday = 昨日 { $time }
date-month-day = { $month }月{ $day }日
calendar-title = { $year }年{ $month }月
calendar-weekday =
    { $day ->
        [1] 月
        [2] 火
        [3] 水
        [4] 木
        [5] 金
        [6] 土
       *[7] 日
    }

duration-short-week = { $n }週間
duration-short-day = { $n }日
duration-short-hour = { $n }時間
duration-short-minute = { $n }分
duration-short-second = { $n }秒
duration-short-pair = { $first } { $second }
duration-seconds =
    { $s ->
       *[other] { $s }秒
    }
duration-minutes =
    { $m ->
       *[other] { $m }分{ $s }秒
    }
duration-hours =
    { $h ->
       *[other] { $h }時間{ $m }分
    }
duration-days =
    { $d ->
       *[other] { $d }日{ $h }時間
    }
remaining-minutes =
    { $m ->
       *[other] { $m }分
    }
remaining-hours =
    { $h ->
       *[other] { $h }時間
    }

boot-root-missing = キーチェーンにマスターキーがありません。リセットすると元の認証情報保管庫は別名で残り、ホストとグループは維持されます。保存済みのパスワードと秘密鍵は復旧できないため、再入力が必要です。
    .windows = Windows 資格情報マネージャーにマスターキーがありません。リセットすると元の認証情報保管庫は別名で残り、ホストとグループは維持されます。保存済みのパスワードと秘密鍵は復旧できないため、再入力が必要です。
    .linux = システムのキーリングにマスターキーがありません。リセットすると元の認証情報保管庫は別名で残り、ホストとグループは維持されます。保存済みのパスワードと秘密鍵は復旧できないため、再入力が必要です。
boot-root-missing-recoverable = キーチェーンにマスターキーがありません。保存済みの復旧キーでログイン情報を復旧できます。キーがない場合はリセットが必要です。
    .windows = Windows 資格情報マネージャーにマスターキーがありません。保存済みの復旧キーでログイン情報を復旧できます。キーがない場合はリセットが必要です。
    .linux = システムのキーリングにマスターキーがありません。保存済みの復旧キーでログイン情報を復旧できます。キーがない場合はリセットが必要です。

hosts-column-name = 名前
hosts-column-host = アドレス
hosts-column-user = ユーザー
hosts-column-port = ポート
hosts-column-group = グループ
hosts-column-tags = タグ
hosts-column-last-used = 最終使用
hosts-column-auth = ログイン方法
hosts-column-status = 状態
hosts-column-cpu = CPU
hosts-column-memory = メモリ
hosts-column-disk = ディスク
hosts-column-load = 負荷
hosts-column-network = ネット ↓ / ↑
hosts-column-uptime = 稼働時間
hosts-column-os = システム
hosts-column-latency = 遅延
hosts-column-actions = 操作
hosts-column-not-sortable = この列は並べ替えできません
hosts-ungrouped = グループなし
hosts-auth-password = パスワード
hosts-auth-key = SSH 鍵
hosts-auth-agent = ローカルの ssh-agent
hosts-auth-keyboard-interactive = キーボード対話式
hosts-delete-in-use = { $name } は { $by } の踏み台ホストです

editor-copy-name = { $name } のコピー
editor-host-missing = ホストがありません
editor-port-invalid = ポートは 1～65535 で指定してください
editor-proxy-host-missing = プロキシホストがありません
editor-proxy-port-invalid = プロキシポートは 1～65535 で指定してください
editor-tags-invalid = タグは最大16個、各1～32文字です。カンマと制御文字は使用できません
editor-password-reentry = 接続先が変わりました。パスワードを再入力してください
editor-proxy-password-reentry = 接続先が変わりました。プロキシのパスワードを再入力してください
editor-password-clear-undone = 他の場所で変更されたため、パスワードの消去を取り消しました
editor-proxy-password-clear-undone = 他の場所で変更されたため、プロキシのパスワードの消去を取り消しました
editor-host-key-not-found = ホスト鍵が見つかりません
editor-deployment-no-action = この配布記録で行える操作はありません
editor-keepalive-off = オフ
editor-keepalive-seconds =
    { $seconds ->
       *[other] { $seconds }秒
    }
editor-startup-invalid = 起動コマンドは1行、1024文字以内で入力してください
editor-test-passed =
    { $latency ->
       *[other] { $latency } ms · { $system } · 指紋 { $fingerprint }
    }
editor-test-passed-bare =
    { $latency ->
       *[other] { $latency } ms · 指紋 { $fingerprint }
    }

deployment-write-pending = 書き込み待ち
deployment-write-unknown = 結果不明
deployment-write-written = 書き込み済み
deployment-write-already-present = 追加済み
deployment-write-already-present-restricted = 追加済み（制限あり）
deployment-write-unsupported = 非対応
deployment-write-failed = 失敗
deployment-verify-not-run = 未検証
deployment-verify-verified = 検証済み
deployment-verify-verified-second-factor = 検証済み（第2要素が必要）
deployment-verify-rejected = 検証失敗
deployment-verify-pending = 確認待ち
deployment-detail-rejected = 考えられる原因は、ディレクトリやファイルの権限が広すぎる、AuthorizedKeysFile の場所が既定と異なる、既存の項目に制限があることです
deployment-detail-unsupported = 手動で追加する公開鍵
deployment-source-external = 外部で配布
deployment-revoke-sent = 失効処理中
deployment-revoke-revoked = 失効済み
deployment-revoke-kept = 未失効
deployment-revoke-manual = 手動での削除が必要です
deployment-revoke-no-line = ホストに該当行はありません
deployment-revoke-no-file = ホストに authorized_keys はありません
deployment-revoke-by-confirmation = 手動確認により失効済み
deployment-revoke-still-accepted = ホストはまだこの公開鍵を受け付けます。AuthorizedKeysFile を確認してください
deployment-revoke-unchecked = ホストが鍵を受け付けるか未確認です
deployment-revoke-ambiguous = authorized_keys に同じ行が複数あります
deployment-revoke-changed = 失効処理中に行が変更されました
deployment-revoke-denied = 書き込み権限がありません
deployment-revoke-failed = 失効処理に失敗しました
deployment-revoke-target-changed = 接続先が変わりました
deployment-revoke-no-record = 該当行の記録がありません
deployment-revoke-in-use = { $by } でも使用中

keys-default-name = ed25519 鍵 { $date }
keys-delete-in-use = { $by } で使用中
keys-deploy-busy = 配布中
keys-record-added = 追加済み

theme-builtin-dark = ダーク
settings-theme-not-found = テーマが見つかりません
settings-theme-invalid = テーマファイルが無効です
settings-language-invalid = 言語タグが無効です
settings-shortcut-key = 未対応のキーです
settings-shortcut-terminal = このショートカットはターミナル用に予約されています
settings-shortcut-reserved = システムまたはメニューが使用中です
settings-shortcut-modifier = Command または Control が必要です
    .windows = Ctrl が必要です
    .linux = Ctrl が必要です

error-data-dir-locked = 別の Rokan プロセスがデータディレクトリを使用中です
error-data-dir-io = データディレクトリを読み書きできません
error-io = ファイルの読み書きに失敗しました
error-themes-unreadable = テーマフォルダ { $file } を読み取れません。内蔵テーマのみ使用できます
error-unavailable = 現在利用できません
error-terminal-thread = ターミナルの更新スレッドを開始できませんでした。
error-local-user-unknown = ローカルユーザー名が不明です
error-keystore-unavailable = キーチェーンを利用できません
    .windows = Windows 資格情報マネージャーを利用できません
    .linux = システムのキーリングを利用できません
error-keystore-rejected = キーチェーンへのアクセスが拒否されました
    .linux = システムのキーリングへのアクセスが拒否されました
error-root-change-interrupted = マスターキーの変更が中断されました。Rokan を終了し、再度開いて続行してください。
error-keystore-changed = Rokan が書き込み中にキーチェーンの項目が変更されました。再試行してください。
    .windows = Rokan が書き込み中にWindows 資格情報マネージャーの項目が変更されました。再試行してください。
    .linux = Rokan が書き込み中にシステムのキーリングの項目が変更されました。再試行してください。
error-keystore-unconfirmed = キーチェーンの変更を確認できませんでした。Rokan を終了して開き直し、有効なパスワードを確認してください。
    .windows = Windows 資格情報マネージャーの変更を確認できませんでした。Rokan を終了して開き直し、有効なパスワードを確認してください。
    .linux = システムのキーリングの変更を確認できませんでした。Rokan を終了して開き直し、有効なパスワードを確認してください。
error-vault-slots = キーチェーンの保管庫項目が破損しているか未対応です
    .windows = Windows 資格情報マネージャーの保管庫項目が破損しているか未対応です
    .linux = システムのキーリングの保管庫項目が破損しているか未対応です
error-vault-mismatch = データベースとキーチェーンの項目が別の保管庫に属しています
    .windows = データベースとWindows 資格情報マネージャーの項目が別の保管庫に属しています
    .linux = データベースとシステムのキーリングの項目が別の保管庫に属しています
error-vault-root-reappeared = 起動中にキーチェーンの項目が変更されました
    .windows = 起動中にWindows 資格情報マネージャーの項目が変更されました
    .linux = 起動中にシステムのキーリングの項目が変更されました
error-vault-recovery-needed = リセットが中断されました。残ったファイルは手動での復旧が必要です
error-vault-format =
    { $version ->
       *[other] ログイン情報の形式バージョン { $version } は未対応です
    }
error-vault-store = データベースエラー
error-vault-crypto = ログイン情報を復号できません
error-vault-rng = 乱数源を利用できません
error-vault-wrong-password = パスワードが違います
error-recovery-word-count =
    { $count ->
       *[other] 復旧キーは24語です。入力は{ $count }語です。
    }
error-recovery-unknown-word =
    { $position ->
       *[other] { $position } 番目の単語は復旧キーに使用できません。
    }
error-recovery-checksum = 復旧キーが無効です。単語の書き写しに誤りがないか確認してください。
error-recovery-other-vault = この復旧キーは別の Rokan 保管庫のものです。
error-vault-not-recoverable = 保存データが破損しているため、復旧キーでは復旧できません。
error-password-empty = パスワードを入力してください。
error-backup-password = バックアップを書き出すにはロック用パスワードを入力してください。
error-backup-not-a-backup = Rokan のバックアップではありません。
error-backup-too-large = バックアップファイルが大きすぎます。
error-backup-other-root = 復旧キーが異なります。バックアップを作成した Rokan の復旧キーを入力してください。
error-backup-other-vault = 同じ復旧キーを使用する別の Rokan 保管庫のバックアップのため、ここでは復元できません。
error-backup-damaged = バックアップファイルが破損しているか変更されています。
error-backup-unsafe = バックアップのデータが検証に失敗したため復元できません。
error-backup-in-data-dir = Rokan のデータフォルダ外にバックアップを保存してください。
error-restore-stale = バックアップの検証結果は無効になりました。ファイルを選び直してください。
error-restore-may-finish = { $error } 次回の Rokan 起動時に復元が完了する場合があります。中止するには復元をキャンセルしてください。
error-restore-item-missing = 必要なキーチェーン項目がないため復元が完了していません。
    .windows = 必要なWindows 資格情報マネージャー項目がないため復元が完了していません。
    .linux = 必要なシステムのキーリングの項目がないため復元が完了していません。
error-restore-staged = 復元の完了待ちです。先に Rokan を終了して開き直してください。
error-vault-password-required = このコンピューターにはシステムのキーサービスがないため、ロック用パスワードが必要です。
lock-wait =
    { $seconds ->
       *[other] パスワードの誤入力が多すぎます。{ $seconds }秒後に再試行してください。
    }
error-connection-not-found = ホストが見つかりません
error-connection-in-use =
    { $count ->
       *[other] ホスト { $count } 台で踏み台として使用中
    }
error-connection-jump-cycle = 踏み台の経路にホスト自身が含まれています
error-connection-nested-jump = 踏み台ホストに別の踏み台やプロキシは設定できません
error-connection-incomplete = ホストの設定を確認してください
error-connection-invalid = { $field } が無効です
error-host-settings-changed = 操作中にホストの設定が変わりました。もう一度お試しください
error-connection-changed = このホストの設定は他の場所で変更されました
error-key-need-passphrase = 秘密鍵が暗号化されています。パスフレーズが必要です
error-key-bad-passphrase = パスフレーズが違います
error-key-too-many-rounds = 鍵の暗号化の反復回数が多すぎます
error-key-name = 鍵名は制御文字を除く1～64文字で入力してください
error-key-unsupported = 鍵の種類 { $algorithm } は未対応です
error-key-malformed = 有効な OpenSSH 秘密鍵ではありません
error-key-not-found = 鍵が見つかりません
error-key-deploying = 鍵の配布中です
error-key-in-use =
    { $count ->
       *[other] ホスト { $count } 台で使用中
    }
error-ssh-io = ネットワークエラー
error-ssh-timeout = 接続がタイムアウトしました
error-ssh-proxy = プロキシエラー
error-ssh-host-key-rejected = ホスト鍵が拒否されました
error-ssh-auth = 認証に失敗しました
error-ssh-protocol = SSH プロトコルエラー
error-ssh-host-key = { $host } のホスト鍵は信頼されていません
error-ssh-channel = セッションチャネルエラー
error-locked = Rokan はロックされています
error-command-output = コマンド出力が上限を超えました
error-command-deadline = コマンドがタイムアウトしました
error-deployment-changed = 配布記録または接続先が変わったため、一覧を更新しました
error-key-revoke-no-alternative = 他に検証済みのログイン方法がありません
error-key-revoke-confirm = 別のログイン方法に必要な対話操作を実行できませんでした
error-key-revoke-rejected = 別のログイン方法が拒否されました（タッチが必要なエージェントの鍵を含む）。他の方法を使うか、公開鍵を手動で削除してください
error-key-revoke-in-use =
    { $count ->
       *[other] 同じアカウントの他のホスト { $count } 台で使用中
    }
error-key-revoke-first =
    { $count ->
       *[other] 未失効の配布 { $count } 件
    }
error-key-revoke-kept = 失効できませんでした — { $reason }
error-forward-port-in-use = ポートは使用中です
error-forward-permission-denied = このポートで待ち受ける権限がありません
error-forward-bind = このポートで待ち受けできません
error-import-stale = プレビューが古くなっています
error-import-bad-index = インポートの選択がプレビューと一致しません
error-import-overwrite-twice = 2行が同じホストを上書きします
error-import-key-unconfirmed = インポートに使う秘密鍵が未確認です
error-source-not-found = { $file } が見つかりません
error-source-unreadable = { $file } を読み取れません
error-source-too-large = { $file } が大きすぎます
error-source-not-utf8 = { $file } は UTF-8 テキストではありません
error-source-malformed-line =
    { $line ->
       *[other] { $file } の { $line } 行目に形式エラーがあります
    }
error-source-malformed = { $file } の形式が無効です
error-source-version =
    { $version ->
       *[other] 形式バージョン { $version } は未対応です
    }
error-file-not-found = ファイルまたはディレクトリがありません
error-file-permission = 権限がありません
error-file-unsupported = ホストはこの操作に対応していません
error-file-refused = ホストが操作を拒否しました
error-file-protocol = ホストの応答が SFTP に準拠していません
error-file-too-many = 項目が多すぎて表示できません
error-file-timeout = ホストから応答がありません
error-file-closed = SFTP セッションが閉じられました
error-file-local-not-found = ローカルにファイルまたはディレクトリがありません
error-file-local-permission = ローカルファイルへのアクセス権がありません
error-file-local-full = ローカルディスクの空き容量がありません
error-file-local = ローカルファイルの読み書きに失敗しました
error-file-invalid = パスが無効です
error-file-exists = 対象が既に存在します
error-file-not-a-file = 通常ファイルではありません
error-file-busy = このファイルは転送中です
error-file-cannot-replace = 既存ファイルを置換できないホストです。先に削除して再転送してください
error-file-source-changed = 転送中に元のファイルが変わりました
error-file-mismatch = 転送内容が一致しません
error-file-unverified = 転送内容を検証できませんでした
error-file-unconfirmed = 最終段階で接続が切れました。転送先のファイルを確認してください

files-not-connected = セッションが接続されていません
files-no-session = このセッションにはリモートファイルがありません
files-reveal-hidden = 隠しファイルは非表示です
files-list-changed = 一覧が変わりました。再試行してください
files-route-changed = ホストの設定が変わりました。閲覧を続けるには再接続してください
files-not-usable = ファイル名「{ $name }」が無効なため操作できません
files-invalid-name = 名前は必須です。/ は使えません
files-name-exists = 同名の項目が既にあります
files-delete-failed = 「{ $name }」を削除できません — { $reason }
files-move-not-folder = 移動先はフォルダではありません
files-move-into-itself = 「{ $name }」を自身の中に移動できません
files-move-failed = 移動できませんでした — { $name }（{ $reason }）
files-move-unconfirmed = { $name } の結果は不明です（{ $reason }）。移動先を確認してください
files-mode-kind = 権限はファイルとフォルダのみに設定できます。「{ $name }」には設定できません
files-mode-unknown = ホストが権限を返しませんでした
files-mode-unconfirmed = 項目が変わったか、権限が適用されませんでした
files-mode-failed = 「{ $name }」の権限変更に失敗しました — { $reason }
files-special = 「{ $name }」は特殊ファイルのため転送できません
files-column-name = 名前
files-column-size = サイズ
files-column-modified = 変更日時
files-column-mode = 権限
files-column-owner = 所有者
transfer-not-found = この転送は既にありません
transfer-folder-link = 「{ $name }」はフォルダへのシンボリックリンクのため、リンク先をたどりません
transfer-status-verifying = 検証中
transfer-status-reconnecting = 接続が切れました。再接続中
transfer-note-restarted-unverifiable = ホストが転送済み部分を検証できないため、最初から転送します
transfer-note-restarted-mismatch = 転送済み部分が元と異なるため、最初から転送します
transfer-note-resumed = { $size } から再開
transfer-status-queued =
    { $n ->
       *[other] 待機中 { $n }
    }
transfer-status-paused = 一時停止中
transfer-status-waiting = ファイルが既にあります
transfer-note-skipped =
    { $n ->
       *[other] { $n } 件スキップ
    }
transfer-status-failed-part = { $reason } · { $size } 転送済み
transfer-eta = 残り約 { $time }
transfer-about = 約 { $time }
transfer-section-running = 進行中
transfer-section-queued = 待機中
transfer-section-failed = 失敗
transfer-section-done = 完了
transfer-status-preparing = フォルダを読み込み中
transfer-folder-name =
    { $n ->
       *[other] { $name }/（{ $n } ファイル）
    }
transfer-files-failed =
    { $n ->
       *[other] { $n } ファイル失敗 — { $reason }
    }
transfer-summary-count =
    { $n ->
       *[other] 進行中 { $n } 件
    }
transfer-send-stopped = アップロードが完了していません
transfer-edit-stopped = ダウンロードが完了していません
transfer-edit-failed = 「{ $name }」を再アップロードできませんでした — { $reason }
transfer-edit-changed = ホスト上の「{ $name }」が変わった可能性があります。Rokan に戻って上書きまたはスキップを選択してください。
transfer-send-no-dir = ホストに専用ディレクトリを作成できませんでした
transfer-send-disconnected = 未接続です。アップロードするには再接続してください
transfer-send-route-changed = セッション開始後にホストの設定が変わりました。再接続してアップロードしてください
document-changed = ホスト上のファイルが変更されています。まだ保存されていません
document-save-failed = 保存できませんでした：{ $reason }
document-reload = 再読み込み
document-read-only = 書き込み権限がないため、読み取り専用で開きました
document-read-only-encoding = { $encoding } で保存すると元の内容が変わるため、読み取り専用で開きました
document-unencodable = { $encoding } で表せない文字が含まれています
document-binary = テキストとして表示できません
document-binary-size = バイナリファイル · { $size }
document-loading = 読み込み中 { $percent }% · { $loaded } / { $size }
document-saving = 保存中 { $percent }% · { $sent } / { $size }
document-position = { $percent }% · { $at } / { $size }
document-cursor = { $line } 行、{ $column } 列
document-wrap = 自動折り返し
document-mixed = 混在
document-plain = プレーンテキスト
document-unsaved = 未保存
document-close-title = 「{ $name }」への変更を保存しますか？
document-close-note = 保存しない場合、変更は失われます。
document-discard = 保存しない
document-find = 検索
document-replace-with = 置換後の文字列
document-replace-all = すべて置換
document-goto = 移動
document-goto-placeholder = 行番号またはパーセント
document-goto-invalid = 行番号または 0–100% を入力してください
document-find-line = 検索文字列に改行は使えません
document-shrunk = ホスト上のファイルが短くなったか、置き換えられました
monitor-info-unavailable = このホストの構成を更新できません。
monitor-info-model = モデル
monitor-info-frequency = 基本周波数
monitor-info-memory = 総メモリ
monitor-info-swap = スワップ合計
monitor-info-device = デバイス
monitor-info-os = OS
monitor-info-kernel = カーネル
monitor-info-arch = アーキテクチャ
monitor-info-virtualization = 仮想化
monitor-info-bare-metal = 物理マシン
monitor-info-macos-vm = macOS 仮想マシン
monitor-info-unknown = 不明
monitor-info-yes = はい
monitor-info-no = いいえ
monitor-info-intel =
    { $id ->
       *[other] Intel GPU { $id }
    }
monitor-info-amd =
    { $id ->
       *[other] AMD GPU { $id }
    }
monitor-info-nvidia =
    { $id ->
       *[other] NVIDIA GPU { $id }
    }
monitor-info-generic =
    { $id ->
       *[other] GPU { $id }
    }
monitor-alert-cpu =
    { $limit ->
       *[other] CPU 使用率が1分間 { $limit }% を超えています
    }
monitor-alert-memory =
    { $limit ->
       *[other] メモリ使用率が1分間 { $limit }% を超えています
    }
monitor-alert-disk =
    { $percent ->
       *[other] { $path } の使用率は { $percent }% です
    }
monitor-alert-disk-full = ディスク使用率が警告値を超えました
monitor-status-starting = 読み込み中…
monitor-status-slow = 5秒ごと
monitor-status-paused = 一時停止中 — ホストのセッション数が上限に達しました
monitor-status-unsupported = このホストでは未対応です
monitor-status-needs-agent = この Mac のリソースを監視するにはエージェントをインストールしてください
monitor-needs-agent-detail = エージェントはリソース使用状況、プロセス一覧、システム情報を提供します。
monitor-latency =
    { $ms ->
       *[other] { $ms } ms
    }
monitor-agent-unsupported-system = このシステムにはまだ対応していません。
monitor-agent-absent = このホストに軽量エージェントをインストールすると、切断中も1日分の履歴を保持できます。
monitor-agent-authorizing = このアカウントを承認中…
monitor-agent-installing = エージェントをインストール中…
ui-system-agent = エージェント
monitor-agent-active = 実行中
monitor-agent-version = 実行中 · { $version }
monitor-agent-running = エージェントは実行中です。
monitor-agent-removing = エージェントを削除中…
monitor-agent-root-note = エージェントは root 権限で実行されます。
monitor-agent-upgrading = エージェントを更新中…
monitor-agent-stopped = エージェントは停止しています。
monitor-agent-denied = このアカウントにはまだエージェントの使用権限がありません。
monitor-agent-app-outdated = ホスト側のエージェントが新しいため、Rokan を更新してください。
monitor-agent-no-init = このホストは systemd を使用していないためインストールできません。
monitor-agent-fail-root = インストールには root 権限が必要です。root でログインするか、このアカウントに sudo を設定してください。
monitor-agent-fail-password = sudo パスワードが違います。
monitor-agent-fail-sudoer = { $user } は sudoers に登録されていないため root 権限を取得できません。
monitor-agent-fail-tty = このホストで sudo を使うにはターミナルが必要です。root でログインしてインストールしてください。
monitor-agent-fail-foreign = このホストに Rokan 以外が作成した同名の起動項目があります。
monitor-agent-fail-start = エージェントはインストールされましたが、起動できませんでした。
monitor-agent-fail-older = このホストのエージェントは新しいため、そのまま残しました。
monitor-agent-reinstall = 再インストール
monitor-agent-authorize = このアカウントを承認
monitor-agent-retry = 再試行
prompt-sudo-title = 管理者権限が必要です
prompt-sudo-install = { $host } にエージェントをインストールするには root 権限が必要です。{ $user } の sudo パスワードを入力してください。
prompt-sudo-authorize = このアカウントに { $host } のエージェントの使用を許可するには root 権限が必要です。{ $user } の sudo パスワードを入力してください。
prompt-sudo-uninstall = { $host } からエージェントを削除するには root 権限が必要です。{ $user } の sudo パスワードを入力してください。
prompt-sudo-note = パスワードは今回のみ使用し、保存しません。
prompt-sudo-wrong = パスワードが違います。再入力してください。
agent-uninstall-title = エージェントをアンインストールしますか？
agent-uninstall-body = { $host } からエージェントと監視履歴を削除します。このアカウントで保持中のセッションは終了します。
agent-uninstall-others =
    { $count ->
       *[other] このホストでエージェントを使用する他の { $count } アカウントもアクセスできなくなります。
    }
monitor-agent-busy = エージェントは使用中です。処理の完了後に再試行してください。
monitor-agent-changed = 接続が変わりました。もう一度確認してください。
monitor-agent-pending-firewall = ファイアウォール変更の確認待ちの間は、エージェントの置換や削除はできません。
monitor-agent-failed-upload = エージェントをホストにコピーできませんでした。
monitor-agent-failed-checksum = ホスト上のコピーが一致しません。
monitor-agent-failed-execute = このホストにエージェントをインストールまたは実行できませんでした。
monitor-agent-failed-stop = 実行中のエージェントが停止しませんでした。
monitor-agent-failed-remove = エージェントのファイルを削除できませんでした。
monitor-agent-failed-paused = ホストが追加のチャネルを拒否しました。後で再試行してください。
monitor-agent-failed-other = エージェントを変更できませんでした。
monitor-agent-failed-locked = Rokan はロックされています。
monitor-agent-uninstall-action = アンインストール
processes-status-off = リソース監視はオフです
processes-status-waiting = 接続待ち
processes-status-loading = プロセスを読み込み中…
processes-status-paused = 一時停止中 — ホストのセッション数が上限に達しました
processes-status-unsupported = このホストのプロセスを一覧表示できません
processes-status-needs-agent = この Mac のプロセスを表示するにはエージェントをインストールしてください
processes-too-many = プロセスが多すぎて表示できません
processes-row-gone = このプロセスは一覧にありません
processes-row-busy = このプロセスにシグナルを送信中です
processes-denied = ホストがプロセスの終了を拒否しました
processes-changed = 一覧とは別のプロセスに変わりました
processes-foreign = このホストではプロセスを終了できません
processes-unknown = シグナルの送信結果が不明です
processes-confirm-end = 「{ $name }」を終了しますか？
processes-confirm-kill = 「{ $name }」を強制終了しますか？
processes-confirm-end-note =
    { $pid ->
       *[other] PID { $pid }、ユーザー { $user }。終了を要求します（TERM）。プロセスは終了前に後処理できます。
    }
processes-confirm-kill-note =
    { $pid ->
       *[other] PID { $pid }、ユーザー { $user }。直ちに終了します（KILL）。未保存のデータは失われます。
    }
processes-state-running = 実行中
processes-state-sleeping = スリープ中
processes-state-disk = ディスク待ち
processes-state-stopped = 停止中
processes-state-traced = トレース中
processes-state-zombie = ゾンビ
processes-state-idle = アイドル
processes-column-name = 名前
processes-column-pid = PID
processes-column-user = ユーザー
processes-column-cpu = CPU
processes-column-memory = メモリ
processes-column-threads = スレッド
processes-column-state = 状態
processes-column-command = コマンド
transfers-column-direction = 方向
transfers-column-name = 名前
transfers-column-host = ホスト
transfers-column-from = リモートフォルダ
transfers-column-to = ローカルフォルダ
transfers-column-size = サイズ
transfers-column-progress = 状態
transfers-column-speed = 速度
transfers-column-actions = 操作

incomplete-unsupported-option =
    { $line ->
       *[other] { $option } は未対応です（{ $file }:{ $line }）
    }
incomplete-unknown-option =
    { $line ->
       *[other] 不明なオプション { $option }（{ $file }:{ $line }）
    }
incomplete-unsupported-match =
    { $line ->
       *[other] Match { $criterion } は未対応です（{ $file }:{ $line }）
    }
incomplete-bad-line =
    { $line ->
       *[other] 行を解析できません（{ $file }:{ $line }）
    }
incomplete-include-failed =
    { $line ->
       *[other] Include に失敗しました（{ $file }:{ $line }）
    }
incomplete-unresolved-token = { $option } の { $token } を展開できません
incomplete-invalid-value = { $field } が無効です
incomplete-unknown-field = 不明なフィールド { $field }
incomplete-nested-jump = 踏み台ホスト { $hop } に別の踏み台があります
incomplete-jump-not-imported = 踏み台ホスト { $hop } は未インポートです
incomplete-missing-user = ユーザー名がありません
incomplete-no-auth-method = 認証方法がありません
incomplete-key-unusable =
    秘密鍵「{ $path }」— { $problem ->
        [missing] 見つかりません
        [unreadable] 読み取れません
        [too_large] 大きすぎます
        [format] 形式を認識できません
        [unsupported] 未対応の種類です
        [certificate] 秘密鍵ではなく証明書です
        [needs_passphrase] パスフレーズが必要です
        [bad_passphrase] パスフレーズが違います
        [too_many_rounds] 暗号化の反復回数が多すぎます
        [skipped] 未インポート
       *[changed] プレビュー後に変更されました
    }
incomplete-key-not-found = 保管庫に指紋 { $fingerprint } の鍵がありません
incomplete-key-auth-unsupported = 秘密鍵認証は未インポートです。鍵を手動で関連付けてください
incomplete-proxy-unsupported = 未対応のプロキシ形式です

import-row-action-invalid = この行では操作できません
import-key-fixed = 鍵を選択できません
import-stale-reloaded = 古いプレビューを再読み込みしました
import-password-failed = 復号できないためパスワードをインポートしませんでした
import-reason-unavailable = 理由不明
import-duplicate-existing = { $name } と重複
import-duplicate-batch = 今回のインポート内で { $name } と重複
import-auth-key-file = 秘密鍵 { $file }
import-duplicate-shared = { $others } と同じく { $name } と重複しています。上書きできるのは1件のみです
import-change-jump = 踏み台ホストが異なります
import-change-proxy = プロキシが異なります
import-change-auth = 認証方法が異なります
import-key-in-vault = 保管庫に登録済み
import-key-importable = インポート可能
import-key-problem =
    { $problem ->
        [missing] 見つかりません
        [unreadable] 読み取れません
        [too_large] 大きすぎます
        [format] 形式を認識できません
        [unsupported] 未対応の種類です
        [certificate] 秘密鍵ではなく証明書です
        [needs_passphrase] パスフレーズが必要です
        [bad_passphrase] パスフレーズが違います
        [too_many_rounds] 暗号化の反復回数が多すぎます
        [skipped] 未インポート
       *[changed] プレビュー後に変更されました
    }
import-skip-no-host = ホストがありません
import-skip-trashed = ゴミ箱内
import-skip-not-ssh = SSH ホストではありません
import-skip-invalid-host = ホストが無効です
import-skip-invalid-row = 行の形式が無効です

prompt-not-current = 先頭のプロンプトではありません
prompt-answer-count = 回答数がプロンプトと一致しません

session-local = ローカル
session-not-found = セッションが見つかりません
session-tab-not-found = タブが見つかりません
session-pane-not-found = ペインが見つかりません
session-ratio-invalid = 分割比は有限値で指定してください
session-not-reconnectable = セッションに再接続できません
session-disconnect-server = サーバーが接続を終了しました
session-disconnect-keepalive = キープアライブがタイムアウトしました
session-disconnect-io = ネットワークエラー
session-disconnect-local = ローカルで切断しました
session-status-connecting = 接続中
session-status-connected = 接続済み
session-status-disconnected = 切断 · { $reason }
session-status-reconnecting =
    { $secs ->
       *[other] { $secs }秒後に再接続 · { $attempt } 回目
    }
session-status-failed = 失敗 · { $message }
session-status-agent-removed = セッション終了 — エージェント削除済み
session-status-exited =
    { $code ->
       *[other] 終了 · コード { $code }
    }
session-status-exited-unknown = 終了
session-notice-bell = ベル
session-notice-local = ローカルターミナル
ui-session-agent-forwarding-refused = サーバーがローカルの ssh-agent の転送を拒否しました。
session-keep-no-agent = ホストに Rokan エージェントがないため、セッションを保持できません。
session-keep-version = ホストのエージェントがこのバージョンの Rokan と非互換のため、セッションを保持できません。
session-keep-failed = ホストの Rokan エージェントがセッションを開始できないため、保持できません。
session-keep-encoding = ホストの文字コード設定が UTF-8 ではないため、セッションを保持できません。
ui-session-keep-ready = ホストに Rokan エージェントがインストールされています。今後開くターミナルは保持されます。
session-end-title = このセッションを終了しますか？
session-end-message = { $host } に保持されたセッションとその中のプログラムを終了します。
session-end-action = セッションを終了
session-end-failed = セッションを終了できませんでした。
session-reconnected-note = ── { $lost } 接続中断、{ $back } 再接続済み ──

command-control-characters = コマンドバーでは改行と制御文字は使用できません。
command-not-found = この履歴項目は既にありません
search-command-detail = コマンド履歴
search-file-detail = { $host } · { $path }

forward-not-found = 転送設定またはホストが既にありません
forward-reconnect-lost = 接続が切れました。再接続中
forward-reconnecting =
    { $secs ->
       *[other] { $secs }秒後に再接続 · { $attempt } 回目
    }
forward-status-stopped = 停止中
forward-status-starting = 起動中
forward-status-running =
    { $open ->
       *[other] 接続数 { $open } · { $traffic }
    }
forward-speed = ↓ { $received } ↑ { $sent }
forward-target-dynamic = クライアントが指定
forward-target-local = ローカル { $address }
forward-event-created = 作成済み
forward-event-enabled = 有効
forward-event-enabled-auto = 有効 · { $host } と連動
forward-event-disabled = 無効
forward-event-failed = 失敗 · { $reason }
forward-start-failed = { $name } — { $reason }
forwards-start-failed = 転送「{ $names }」を開始できませんでした
forwards-section =
    { $n ->
       *[other] { $group } { $n }
    }
forwards-column-name = 名前
forwards-column-kind = 種類
forwards-column-listen = 待受アドレス
forwards-column-target = 転送先アドレス
forwards-column-host = ホスト
forwards-column-status = 状態
forward-invalid-port = 待受ポートが無効です
forward-invalid-target-port = 転送先ポートが無効です
forward-invalid-target = 転送先ホストが無効です
forward-invalid-bind = 待受アドレスが無効です
forward-invalid-host = ホスト未選択
forward-preview-local = ローカルの { $listen } への接続を { $host } 経由で { $target } に転送します
forward-preview-remote = { $host } 上の { $listen } への接続をローカルの { $target } に転送します
forward-preview-dynamic = ローカル SOCKS5 プロキシ { $listen } への接続は { $host } 経由で外部に出ます

host-key-issue-stale = ホスト鍵の情報が古くなっています
host-key-no-action = このホスト鍵で行える操作はありません
host-key-state-trusted = 信頼済み
host-key-state-unknown = 不明
host-key-state-mismatch = 既知のホスト鍵と一致しません
host-key-state-revoked = 失効済み
host-key-state-cert-authority = @cert-authority 項目のみ該当
host-key-state-file-missing = { $file } がありません
host-key-state-file-unreadable = { $file } を読み取れません
host-key-state-unparsed = { $file } のこのホストの項目を読み取れません
host-key-resolving = ホスト鍵の確認中

ui-action-toggle-sidebar = サイドバーを表示／非表示
ui-action-toggle-bottom-panel = 下部パネルを表示／非表示
ui-action-toggle-right-panel = 右パネルを表示／非表示
ui-action-zoom-in = 拡大
ui-action-zoom-out = 縮小
ui-action-end-session = セッションを終了
ui-action-zoom-reset = 実際のサイズ
ui-action-terminal-zoom-in = フォントを拡大
ui-action-terminal-zoom-out = フォントを縮小
ui-action-terminal-zoom-reset = 標準のフォントサイズ
ui-action-previous-prompt = 前のプロンプトへ
ui-action-next-prompt = 次のプロンプトへ
ui-action-new-local-terminal = 新規ローカルターミナル
ui-action-close-tab = タブを閉じる
ui-action-next-tab = 次のタブ
ui-action-previous-tab = 前のタブ
ui-action-find = 検索
ui-action-global-search = 検索
ui-action-split-right = 右に分割
ui-action-split-down = 下に分割
ui-action-expand-pane = ペインを拡大／復元
ui-action-close-pane = ペインを閉じる
ui-action-move-pane-left = ペインを左に移動
ui-action-move-pane-right = ペインを右に移動
ui-action-move-pane-up = ペインを上に移動
ui-action-move-pane-down = ペインを下に移動
ui-action-move-pane-to-new-tab = ペインを新規タブに移動
ui-action-focus-next-pane = 次のペイン
ui-action-focus-previous-pane = 前のペイン
ui-action-focus-command-bar = コマンドバーに移動
ui-action-settings = 設定…
ui-action-lock = Rokan をロック
ui-nav-more = その他のページ
ui-nav-overview = 概要
ui-nav-terminal = 端末
ui-nav-transfers = 転送
ui-nav-forwards = ポート転送
ui-nav-containers = コンテナ
ui-nav-manage = 管理
ui-nav-ai = AI
ui-nav-settings = 設定
ui-settings-search = 設定を検索
ui-empty-overview = ホストはありません
ui-empty-terminal = セッションはありません
ui-empty-terminal-hint = 概要または検索からホストに接続するか、ローカルターミナルを開いてください
ui-in-progress = 進行中
ui-failed = 失敗
ui-state-succeeded = 完了
ui-menu-app-about = Rokan について
ui-menu-app-hide = Rokan を非表示
ui-menu-app-hide-others = ほかを非表示
ui-menu-app-show-all = すべてを表示
ui-menu-app-quit = Rokan を終了
ui-menu-edit = 編集
ui-menu-view = 表示
ui-menu-window = ウインドウ
ui-menu-undo = 取り消す
ui-menu-redo = やり直す
ui-menu-cut = カット
ui-menu-copy = コピー
ui-menu-paste = ペースト
ui-menu-select-all = すべてを選択
ui-menu-minimize = しまう
ui-window-maximize = 最大化
ui-window-restore = 元に戻す
ui-menu-zoom = 拡大／縮小
ui-menu-bring-all-to-front = すべてを手前に移動
ui-boot-starting = 起動中
ui-boot-denied-title = Rokan にキーチェーンへのアクセスが必要です
    .windows = Rokan には Windows 資格情報マネージャーへのアクセスが必要です
    .linux = Rokan にはシステムのキーリングへのアクセスが必要です
ui-boot-denied-note = Rokan は起動時に毎回 macOS キーチェーンからマスターキーを読み取ります。アクセス要求が拒否されたか、閉じられました。
    .linux = マスターキーはシステムのキーリングに保存され、起動のたびに読み取られます。今回のロック解除の要求は拒否されたか、閉じられました。
ui-boot-denied-retry = 「再試行」をクリックすると macOS の確認画面が再表示されます。
    .linux = 再試行すると、キーリングのロック解除がもう一度求められます。
ui-boot-denied-allow = macOS の確認画面で Mac のログインパスワードを入力し、「常に許可」をクリックしてください。次に Rokan を更新するまで、起動時に確認画面は表示されません。
    .linux = 表示された画面にキーリングのパスワードを入力してください。通常はこのコンピューターのログインパスワードと同じです。
ui-boot-waiting-note = Rokan は起動時に毎回 macOS キーチェーンからマスターキーを読み取ります。Rokan の更新後は、macOS がアクセスの許可を再度求めることがあります。
    .windows = マスターキーは Windows 資格情報マネージャーに保存され、起動のたびに読み取られます。今回は通常より時間がかかっています。
    .linux = マスターキーはシステムのキーリングに保存され、起動のたびに読み取られます。キーリングがロックされている場合は、パスワードの入力が求められます。
ui-boot-unavailable-title = キーチェーンを読み取れません
    .windows = Windows 資格情報マネージャーを読み取れません
    .linux = システムのキーリングを読み取れません
ui-boot-unavailable-note = macOS キーチェーンを一時的に利用できません。ログインキーチェーンがロックされているか、ファイルに問題がある可能性があります。
    .windows = Windows 資格情報マネージャーを一時的に利用できません。
    .linux = マスターキーはシステムのキーサービスに保存されていますが、サービスが起動していないか、インストールされていないか、一時的に利用できません。保存済みのデータに影響はありません。
ui-boot-unavailable-unlock = 「キーチェーンアクセス」でログインキーチェーンのロックを解除し、「再試行」をクリックしてください。
    .windows = 資格情報マネージャーで Windows 資格情報にアクセスできることを確認し、「再試行」をクリックしてください。
    .linux = キーサービスを削除した場合は、gnome-keyring パッケージ（KDE では KWallet）を再インストールしてから再試行してください。
ui-boot-unavailable-restart = まだ読み取れない場合は Mac を再起動し、Rokan を開き直してください。
    .windows = まだ読み取れない場合は PC を再起動し、Rokan を開き直してください。
    .linux = それでも読み取れない場合は、デスクトップにログインし直してから Rokan を開いてください。
ui-boot-system-code =
    { $code ->
       *[other] システムの応答 { $code }
    }
ui-boot-missing-title = キーチェーンにマスターキーがありません
    .windows = Windows 資格情報マネージャーにマスターキーがありません
    .linux = システムのキーリングにマスターキーがありません
ui-boot-missing-note = このキーがないと Rokan は保存済みのパスワードと秘密鍵を読み取れません。バックアップから復元するか、バックアップがなければ保管庫をリセットしてください。
ui-boot-missing-restore = 復元するには、エクスポート済みのバックアップファイルまたはクラウドバックアップを選択してください。
ui-boot-missing-reset = リセットすると元の保管庫は別名で残り、ホストとグループは維持されます。保存済みのパスワードと秘密鍵は再入力が必要です。
ui-boot-recover-note = 復旧キーで保存済みのパスワードと秘密鍵を復旧し、マスターキーをキーチェーンに戻します。
    .windows = 復旧キーで保存済みのパスワードと秘密鍵を復旧し、マスターキーをWindows 資格情報マネージャーに戻します。
    .linux = 復旧キーで保存済みのパスワードと秘密鍵を復旧し、マスターキーをシステムのキーリングに戻します。
ui-boot-repeat-password = 新しいパスワードを再入力
ui-boot-password-title = ロック用パスワードを設定
ui-boot-password-note = このコンピューターにはシステムのキーサービスがないため、マスターキーはこのパスワードで暗号化して保存されます。起動のたびに入力が必要です。忘れた場合は復旧キーが必要です。
ui-boot-password-set = パスワードを設定
ui-boot-password-required = このコンピューターにはシステムのキーサービスがありません。マスターキーを暗号化して保存するため、新しいロック用パスワードを設定してください。
ui-boot-reset = リセット…
ui-boot-running-title = Rokan は既に実行中です
ui-boot-running-note = 別の Rokan がこのデータディレクトリを使用中です。同時には使用できません。もう一方を終了し、「再試行」をクリックしてください。
ui-boot-restart-note = 前回のマスターキー変更が中断されました。Rokan を開き直して完了してください。保存済みのログイン情報に影響はありません。
ui-boot-failed-title = Rokan を起動できません
ui-boot-failed-retry = 「再試行」をクリックしてください。
ui-boot-failed-contact = Rokan を起動できない場合は上のエラーを hello@rokan.dev に送信してください。
ui-retry = 再試行
ui-quit = 終了
ui-reset = リセット
ui-reset-confirm-title = 保管庫をリセット
ui-lock-title = Rokan はロックされています
ui-lock-password = ロック用パスワード
ui-lock-unlock = ロック解除
ui-lock-forgot = 復旧キーでロック解除…
ui-lock-waiting-n =
    { $n ->
       *[other] Rokan のロック中に { $n } 件の接続が切れました。解除後に自動で再接続します。
    }
ui-lock-reset-title = ロック用パスワードをリセット
ui-lock-recovery-words = 復旧キー（24語）
ui-lock-read-file = ファイルから読み込む…
ui-lock-new-password = 新しいパスワード
ui-lock-repeat-password = 新しいパスワードを再入力
ui-lock-reset = パスワードをリセットしてロック解除
ui-lock-back = 戻る
ui-lock-password-empty = 新しいパスワードを入力してください。
ui-lock-password-mismatch = パスワードが一致しません。
ui-settings-security = セキュリティ
ui-security-password = ロック用パスワード
ui-security-password-set = パスワードを設定…
ui-security-password-change = パスワードを変更…
ui-security-password-remove = パスワードを削除…
ui-security-set-title = ロック用パスワードを設定
ui-security-change-title = ロック用パスワードを変更
ui-security-remove-title = ロック用パスワードを削除
ui-security-set-confirm = パスワードを設定
ui-security-change-confirm = パスワードを変更
ui-security-remove-confirm = パスワードを削除
ui-security-current-password = 現在のパスワード
ui-security-password-empty = パスワードを入力してください。
ui-security-show-recovery-first = 先に復旧キーを表示…
ui-security-idle = 操作がないときにロック
ui-security-idle-never = しない
ui-security-idle-minutes-n =
    { $n ->
       *[other] { $n }分後
    }
ui-security-sleep = Mac のスリープ時または画面ロック時にロック
    .windows = PC のスリープ時または画面ロック時にロック
    .linux = コンピューターのスリープ時または画面ロック時にロック
ui-security-set-password-first = ロック用パスワードが必要です
ui-security-recovery = 復旧キー
ui-security-recovery-saved = バックアップ済み
ui-security-recovery-unsaved = 未バックアップ
ui-security-recovery-show = 復旧キーを表示…
ui-recovery-title = 復旧キー
ui-recovery-password = 復旧キーを表示するにはロック用パスワードを入力してください。
ui-recovery-reveal = 表示
ui-recovery-intro = この24語を書き留めるかファイルに保存し、安全に保管してください。ロック用パスワードを忘れたときのリセットや、キーチェーンからマスターキーが失われたときのログイン情報の復旧に使えます。この24語を知る人は誰でも保存済みのログイン情報を読み取れます。
    .windows = この24語を書き留めるかファイルに保存し、安全に保管してください。ロック用パスワードを忘れたときのリセットや、Windows 資格情報マネージャーからマスターキーが失われたときのログイン情報の復旧に使えます。この24語を知る人は誰でも保存済みのログイン情報を読み取れます。
    .linux = この24語を書き留めるかファイルに保存し、安全に保管してください。ロック用パスワードを忘れたときのリセットや、マスターキーが失われたときのログイン情報の復旧に使えます。この24語を知る人は誰でも保存済みのログイン情報を読み取れます。
ui-recovery-not-wallet = 暗号資産ウォレットのシードフレーズではありません。
ui-recovery-word-n =
    { $n ->
       *[other] { $n } 番目の単語
    }
ui-recovery-qr = 復旧キーの QR コード
ui-recovery-save = ファイルに保存…
ui-recovery-saved = 保存を確認
ui-recovery-close = 閉じる
ui-boot-recover = 復旧
ui-boot-recover-password = 新しいロック用パスワード（任意）
ui-settings-import-backup = インポートとバックアップ
ui-settings-layout = レイアウト
ui-settings-layout-panels = パネル配置
ui-settings-layout-hint = ページごとに保存されます
ui-settings-layout-reset = 標準配置に戻す
ui-auto-collapse = 狭いウインドウでは自動でパネルを折りたたむ
ui-security-lock-now = 今すぐロック
ui-security-lock = ロック
ui-security-password-on = 有効
ui-security-password-kept = 有効。このコンピューターにはシステムのキーサービスがなく、マスターキーはこのパスワードで暗号化して保存されるため、削除できません。
ui-security-password-off = 未設定
ui-security-auto-lock = 自動ロック
ui-security-auto-lock-unavailable = 自動ロックを利用できません。手動でロックしてください。
ui-security-while-locked = ロック中
ui-security-locked-work = セッション、ポート転送、ファイル転送
ui-security-locked-work-hint = 内容を隠す
ui-security-locked-work-state = 実行を継続
ui-security-locked-notices = 通知内容
ui-security-locked-notices-state = 非表示
ui-backup-export = バックアップをエクスポート
ui-backup-export-hint = ホスト、鍵、ログイン情報、ホストの信頼記録、コマンド履歴、設定を1つの暗号化ファイルに保存します。
ui-backup-export-open = バックアップをエクスポート…
ui-backup-export-title = バックアップをエクスポート
ui-backup-export-note = このファイルを開けるのは、このコンピュータの Rokan または現在の復旧キーのみです。別のコンピュータで開くには復旧キーが必要です。
ui-backup-export-password = バックアップをエクスポートするにはロック用パスワードを入力してください。
ui-backup-export-confirm = エクスポート…
ui-backup-exported = バックアップを保存しました。
ui-backup-restore = バックアップから復元
ui-backup-restore-open = バックアップファイルから復元…
ui-backup-restore-title = バックアップから復元
ui-backup-checking = バックアップを確認中…
ui-backup-restore-password = このコンピュータの Rokan で作成したバックアップです。開くにはロック用パスワードを入力してください。
ui-backup-restore-words = 別の復旧キーで作成したバックアップです。開くには作成時の復旧キーを入力してください。
ui-backup-created = バックアップ作成日時 { $time }。全セッションを切断して Rokan を終了します。再度開くと復元が完了します。
ui-backup-restore-archive = 現在のデータはアーカイブしてデータフォルダに残します。
ui-backup-restore-archive-key = アーカイブを開くには元の復旧キーが必要です。
ui-backup-restore-no-password = 復元後はロック用パスワードが未設定になります。再設定できます。
ui-backup-restore-locked = Rokan はロック状態で開きます。現在のロック用パスワードで解除してください。
ui-backup-restore-confirm = 復元
ui-backup-pending-title = 復元の準備完了
ui-backup-pending-note = Rokan を終了して開き直すと復元が完了します。すべての接続が切断されます。
ui-backup-pending-cancel = 復元をキャンセル
ui-backup-pending-quit = Rokan を終了
ui-notice-locked-title = Rokan
ui-notice-locked-body = 新しい通知 1 件
ui-notice-transfers-done =
    { $done ->
       *[other] { $done } 件完了
    }
ui-notice-transfers-done-failed =
    { $done ->
       *[other] { $done } 件完了、{ $failed } 件失敗
    }
ui-diagnostics = 診断
ui-log-verbose = 詳細ログ
ui-log-verbose-hint = 問題の再現用にプロトコルの詳細を記録します。次回起動時にオフになります。
ui-log-title = 診断ログ
ui-log-hint = パスワード、鍵、ターミナルの内容は記録しません
ui-log-export = 診断ログをエクスポート…
ui-log-export-title = 診断ログをエクスポート
ui-log-export-confirm = エクスポート
ui-log-redact = ホスト名、アドレス、ユーザー名を隠す
ui-log-redact-hint = 他のドメイン名が残る場合があります。送信前にファイルを確認してください。
ui-log-active = 詳細ログが有効です
ui-transfer-notice = 転送完了
ui-cancel = キャンセル
ui-continue = 続ける
ui-welcome-title = Rokan
ui-welcome-subtitle = 初回起動 · 後から設定を変更できます
ui-welcome-scale = インターフェイスのサイズ
ui-welcome-scale-hint = ターミナルの文字サイズは別設定 · ⌘+ / ⌘−
    .windows = ターミナルの文字サイズは別設定 · Ctrl+= / Ctrl+−
    .linux = ターミナルの文字サイズは別設定 · Ctrl+= / Ctrl+−
ui-welcome-scale-default =
    { $percent ->
       *[other] { $percent } · 標準
    }
ui-welcome-import-hint = 任意
ui-welcome-import-ssh = OpenSSH 設定
ui-welcome-import-none = 未検出
ui-welcome-import-open = インポート…
ui-welcome-import-source = { $source } をインポート…
ui-welcome-start = 使い始める
ui-language = 言語
ui-language-system = システム設定に従う
ui-ui-scale = 表示倍率
ui-sample-host = prod-web-01
ui-settings-general = 一般
ui-settings-immediate = 変更はすぐに反映されます
ui-settings-appearance = 外観
ui-settings-terminal = ターミナル
ui-settings-monitor = 監視
ui-settings-shortcuts = ショートカット
ui-settings-file-opener = リモートファイルを開くアプリ
ui-settings-file-opener-built-in = 内蔵エディタ
ui-settings-file-opener-external = 外部エディタ
ui-settings-editor = 外部エディタ
ui-settings-editor-hint = ファイルパネルからリモートファイルを開きます。未選択時はシステム標準のテキストエディタを使います。
    .windows = リモートファイルを指定のエディタまたは関連付けられたアプリで開きます。関連付けがない場合はメモ帳を使います。
ui-settings-editor-default = 標準テキストエディタ
ui-settings-editor-choose = 選択…
ui-settings-editor-reset = 標準に戻す
ui-settings-auto-connect = 起動時に自動接続
ui-settings-auto-connect-hint = 起動後、Rokan エージェントがあるホストにバックグラウンドで接続します。ターミナルは開きません。
ui-settings-launch = 前回のターミナル
ui-settings-launch-none = 復元しない
ui-settings-launch-restore = 復元
ui-settings-launch-at-login = サインイン時に Rokan を起動
ui-settings-launch-at-login-hint = Windows へのサインイン時にメインウィンドウを表示せず、バックグラウンドで起動します。
    .linux = サインイン時にバックグラウンドで起動し、トレイアイコンだけを表示します。システムトレイがない場合は、通常どおりメインウインドウを開きます。
ui-theme = テーマ
ui-theme-invalid = 無効
ui-ui-scale-hint = ターミナルの文字サイズは変わりません
ui-density = リストの密度
ui-density-compact = コンパクト
ui-density-standard = 標準
ui-theme-hint = テーマファイルに対応
ui-ui-font = 表示フォント
ui-ui-font-system = システム標準
ui-reduce-motion = 視差効果を減らす
ui-reduce-motion-hint = 画面遷移と読み込み時のアニメーションをオフにします
ui-reduce-motion-system = システム設定に従う
ui-reduce-motion-on = 有効にする
ui-reduce-motion-off = 無効にする
ui-settings-font = フォント
ui-settings-behavior = 入力とクリップボード
ui-terminal-font = ターミナルのフォント
ui-terminal-font-hint = 中国語、日本語、韓国語にシステムフォントを使用
ui-terminal-font-size = ターミナルの文字サイズ
ui-terminal-copy = コピー
ui-terminal-paste = ペースト
ui-terminal-uploading = ホストにアップロード中…
ui-terminal-uploaded = アップロード完了。ターミナルが変わったためパスは入力していません。
ui-terminal-insert-path = パスを挿入
ui-link-confirm-title = リンクを開く
ui-link-open = 開く
ui-scrollback = スクロールバック行数
ui-osc52-write = リモートからクリップボードへの書き込み
ui-option-as-meta = Option を Meta キーとして使用
    .windows = Alt を Meta キーとして使用
    .linux = Alt を Meta キーとして使用
ui-shortcut-action = 操作
ui-shortcut-none = なし
ui-shortcut-recording = ショートカットを入力
ui-shortcut-conflict = { $key } は「{ $actions }」と重複します
ui-shortcut-system = システムや他のアプリのショートカットが優先される場合があります
ui-shortcut-replace = 置換
ui-shortcut-reset = 標準に戻す
ui-shortcut-reset-all = すべて標準に戻す
ui-local-terminal = ローカルターミナル
ui-notifications = 通知
ui-notifications-unread =
    { $n ->
       *[other] 未読 { $n } 件
    }
ui-status-connected =
    { $n ->
       *[other] 接続中 { $n } / { $total }
    }
ui-status-sessions =
    { $n ->
       *[other] セッション { $n }
    }
ui-status-forwards =
    { $n ->
       *[other] ポート転送 { $n }
    }
ui-status-transfers =
    { $down ->
       *[other] ダウンロード { $down } · アップロード { $up }
    }
ui-status-transfers-speed =
    { $down ->
       *[other] ダウンロード { $down } · アップロード { $up } · { $speed }
    }
ui-close-tab = タブを閉じる
ui-duplicate-session = セッションを複製
ui-action-sync-input = 入力を同期
ui-sync-input-help = 同期を停止するまで、受信側のどのターミナルでのキー入力も（パスワードを含む）、コマンドバーから送信するコマンドも、選択した全セッションに送られます。
ui-sync-receiving =
    { $n ->
        [0] このターミナルのみ同期入力を受信
       *[other] このターミナルと他の { $n } 台が同期入力を受信
    }
ui-sync-not-receiving = このターミナルは同期入力を受信しません
ui-sync-exclude = 受信しない
ui-sync-include = 受信する
ui-sync-tab = 同期入力を受信中
ui-action-command-bar = コマンドバー
ui-command-bar-placeholder = コマンドを入力
ui-command-bar-placeholder-all =
    { $n ->
       *[other] コマンドを入力し、Return で { $n } 台のターミナルに送信
    }
    .windows =
        { $n ->
           *[other] コマンドを入力し、Enter で { $n } 台のターミナルに送信
        }
    .linux =
        { $n ->
           *[other] コマンドを入力し、Enter で { $n } 台のターミナルに送信
        }
ui-command-bar-hint = 現在の入力位置に行を挿入し、Return を送信します。空白で始まる行は履歴に残りません。
    .windows = 現在の入力位置に行を挿入し、Enter を送信します。空白で始まる行は履歴に残りません。
    .linux = 現在の入力位置に行を挿入し、Enter を送信します。空白で始まる行は履歴に残りません。
ui-command-none-sent = 送信できる接続済みターミナルがありません
ui-command-sent-partial =
    { $n ->
       *[other] 受信したターミナルは { $n } 台のみです
    }
ui-command-history = コマンド履歴
ui-command-history-count =
    { $n ->
       *[other] { $n }
    }
ui-command-history-empty = コマンドバーから送信した行がここに残ります。
ui-command-history-clear = 履歴を消去
ui-command-history-clear-confirm = コマンド履歴をすべて削除しますか？取り消せません。
ui-session-succeeded = コマンド成功
ui-session-failed = コマンド失敗
ui-session-ended = コマンド終了
ui-session-interrupted = 接続中断
ui-session-kept-help = ホストの Rokan エージェントが保持しています。タブを閉じてもセッションは残り、ホストに再接続すると再開します。
ui-reconnect = 再接続
ui-close-pane = ペインを閉じる
ui-all-sessions = 全セッション
ui-all-sessions-position =
    { $tab ->
       *[other] タブ { $tab }、ペイン { $pane }
    }
ui-split = 分割
ui-split-new = ペインを分割
ui-split-left = 左に分割
ui-split-right = 右に分割
ui-split-up = 上に分割
ui-split-down = 下に分割
ui-expand-pane = ペインを最大化
ui-restore-pane = ペインを復元
ui-split-move = ペインを移動
ui-pane-move-left = 左に移動
ui-pane-move-right = 右に移動
ui-pane-move-up = 上に移動
ui-pane-move-down = 下に移動
ui-pane-move-new-tab = 新規タブに移動
ui-duplicate-split = 同じ接続で分割
ui-keep-session = セッションを保持
ui-keep-on = オン
ui-keep-off = オフ
ui-keep-off-help = 接続が切れるかタブを閉じると、実行中のコマンドは中断されます。ホストの設定でセッション保持をオンにできます。
ui-pane-bell-minutes =
    { $n ->
       *[other] ベル · { $n }分前
    }
ui-pane-bell-hours =
    { $n ->
       *[other] ベル · { $n }時間前
    }
ui-pane-bell-days =
    { $n ->
       *[other] ベル · { $n }日前
    }
ui-search-placeholder = 検索（正規表現）
ui-search-invalid = 無効なパターン
ui-search-no-match = 一致なし
ui-search-previous = 前の一致
ui-search-next = 次の一致
ui-close-search = 検索を閉じる
ui-sidebar-filter = ホストを絞り込む
ui-session-switch = このセッションに切り替える
ui-sidebar-sessions = 現在のセッション
ui-sidebar-count =
    { $n ->
       *[other] { $n }
    }
ui-sidebar-disk =
    { $percent ->
       *[other] ディスク { $percent }
    }
ui-sidebar-cpu =
    { $percent ->
       *[other] CPU { $percent }
    }
ui-scope-all = すべてのホスト
ui-scope-favorites = お気に入り
ui-scope-recent = 最近の接続
ui-sidebar-groups = グループ
ui-sidebar-tags = タグ
ui-splitter = サイズを変更
ui-panel-left = サイドバー
ui-panel-bottom = 下部パネル
ui-panel-right = 詳細
ui-panel-expanded = { $edge }、展開済み
ui-panel-collapsed = { $edge }、折りたたみ済み
ui-panel-unavailable = { $edge }、このページでは利用不可
ui-state-ok = 正常
ui-state-warn = 注意
ui-dock-collapse = パネルを折りたたむ
ui-dock-expand = パネルを展開
ui-dock-maximize = パネルを最大化
ui-dock-restore = パネルを復元
ui-dock-move-leading = 左に移動
ui-dock-move-bottom = 下部に移動
ui-dock-move-trailing = 右に移動
ui-panel-activity = アクティビティ
ui-activity-all = すべて
ui-activity-alerts-only = アラート
ui-activity-empty = アクティビティはありません
ui-activity-no-alerts = アラートはありません
ui-activity-view-session = セッションを表示
ui-panel-overview-bottom = アクティビティと転送
ui-session-age-minutes =
    { $n ->
       *[other] { $n }分
    }
ui-session-age-hours =
    { $n ->
       *[other] { $n }時間
    }
ui-session-age-days =
    { $n ->
       *[other] { $n }日
    }
ui-transfer-download-from = { $host } からダウンロード
ui-transfer-upload-to = { $host } にアップロード
ui-transfer-done-at = { $size } · { $time } 完了
ui-panel-hosts = ホスト
ui-panel-filter = 絞り込み
ui-panel-hosts-count =
    { $n ->
       *[other] ホスト { $n } 台
    }
ui-panel-files = ファイル
ui-panel-monitor = モニター
monitor-shared-memory = 共有メモリ { $size }
ui-monitor-none = セッション未選択
ui-monitor-local = ローカル監視
ui-monitor-local-hint = ローカルターミナルを開き、ウインドウが見える間は毎秒計測します。完全に隠れるか最小化すると一時停止します。
ui-monitor-local-off = ローカル監視はオフです
ui-monitor-local-off-hint = 有効にすると、ローカルターミナルを開き、ウインドウが見える間は毎秒計測します。完全に隠れるか最小化すると一時停止します。
ui-monitor-collection = 収集
ui-monitor-gpu = GPU
ui-monitor-gpu-max = 最大 { $value }
ui-monitor-gpu-count =
    { $n ->
       *[other] { $n } 基
    }
ui-system-config = 構成
ui-system-cores = コア
monitor-info-arm-cores =
    { $count ->
       *[other] { $count } · 高性能 { $performance } + 高効率 { $efficiency }
    }
ui-system-physical =
    { $count ->
       *[other] 物理 { $count }
    }
ui-system-logical =
    { $count ->
       *[other] 論理 { $count }
    }
ui-system-instructions = 命令セット
ui-system-collected = { $time } に収集
ui-system-refresh = 構成を再取得
ui-system-local = この Mac
    .windows = この PC
    .linux = このコンピューター
ui-system-host = ホスト
ui-system-runtime = 稼働状況
ui-system-disk = ドライブ
ui-system-shell = シェル
ui-monitor-off = リソース監視はオフです
ui-monitor-enable = 有効にする
ui-monitor-waiting = 接続後に表示
ui-monitor-range-live = 3分
ui-monitor-range-hour = 1時間
ui-monitor-range-day = 1日
ui-monitor-cpu = CPU
ui-monitor-load = 負荷
ui-monitor-core =
    { $n ->
       *[other] コア { $n }
    }
ui-monitor-memory = メモリ
ui-monitor-swap = スワップ
ui-monitor-network = ネットワーク
ui-monitor-down = 受信
ui-monitor-up = 送信
ui-monitor-io = ディスク I/O
ui-monitor-read = 読み込み
ui-monitor-write = 書き込み
ui-monitor-disks = ディスク
ui-monitor-available = 空き
ui-monitor-high = 高め
ui-monitor-alert = 警告
ui-monitor-enabled = リソース監視
ui-monitor-enabled-hint = 接続中のホストの CPU、メモリ、GPU、ネットワーク、ディスクを定期的に計測します
ui-desktop-refresh = デスクトッププレビューの更新間隔
ui-monitor-cpu-limit = CPU 警告値
ui-monitor-memory-limit = メモリ警告値
ui-monitor-disk-limit = ディスク警告値
ui-monitor-limit-hint = 0 で無効
ui-prompt-sudo-password = sudo パスワード
ui-agent-install = インストール
ui-agent-authorize = 承認
ui-agent-uninstall = エージェントを削除
ui-copy-command = コマンドをコピー
ui-processes-end = プロセスを終了
ui-processes-kill = 強制終了
ui-processes-unknown = 応答がありません。シグナルは送信された可能性があります
ui-panel-processes = プロセス
ui-processes-filter = プロセスを絞り込む
ui-processes-count =
    { $n ->
       *[other] プロセス { $n } 件
    }
ui-processes-order-held = 行の選択中は順序を固定
ui-processes-empty = 一致するプロセスなし
ui-files-up = 親フォルダ
ui-files-path = パス
ui-files-follow = ターミナルの場所に追従
ui-files-follow-unreported = セッションからディレクトリが通知されていません。追従にはシェル連携が必要です。
ui-files-follow-enable-title = シェル連携を有効にしますか？
ui-files-follow-enable-note = セッションからディレクトリが通知されていないため、ファイルパネルは追従できません。有効にすると、このホストで新しく開くターミナルがディレクトリを通知します。bash、zsh、fish に対応します。
ui-files-follow-silent = シェル連携は有効ですが、このセッションからディレクトリが通知されていません。新しく開くターミナルから適用されます。bash、zsh、fish に対応します。
ui-files-follow-windows = Windows ホストのターミナルはディレクトリを通知しないため、ファイルパネルは追従できません。
ui-files-filter = 絞り込み
ui-files-refresh = 更新
ui-files-show-hidden = 隠しファイルを表示
ui-files-no-session = 選択中の SSH セッションのファイルがここに表示されます。
ui-files-offline = 未接続
ui-files-empty = 空のフォルダ
ui-files-no-match = 一致する項目なし
ui-files-kind-folder = フォルダ
ui-files-kind-file = ファイル
ui-files-kind-link = リンク
ui-files-kind-other = 特殊ファイル
ui-files-action-open = 開く
ui-files-action-open-external = 外部エディタで開く
ui-files-action-open-built-in = 内蔵エディタで開く
ui-files-action-rename = 名前を変更
ui-files-new-folder = 新規フォルダ
ui-files-upload-files = ファイル…
ui-files-upload-folder = フォルダ…
ui-files-upload = アップロード…
ui-files-download = ダウンロード
ui-files-edit = 編集
ui-files-download-none = ダウンロードする項目を選択
ui-files-name = 名前
ui-files-delete-confirm = 選択した項目を削除しますか？
ui-files-delete-count =
    { $n ->
       *[other] { $n } 項目
    }
ui-files-delete-note = フォルダ内のすべての項目も削除されます。取り消せません。
ui-files-editor-failed = エディタを開けませんでした
ui-files-copy-path = パスをコピー
ui-files-move = 移動先…
ui-files-move-to = 移動先フォルダ
ui-files-move-action = 移動
ui-files-permissions = 権限…
ui-files-mode-title = 権限
ui-files-mode-octal-invalid = 0～7 の数字3桁
ui-files-mode-owner = 所有者
ui-files-mode-group = グループ
ui-files-mode-others = その他
ui-files-mode-read = 読取
ui-files-mode-write = 書込
ui-files-mode-execute = 実行
ui-files-mode-octal = 8進数
ui-files-mode-apply = 適用
ui-transfers-download = ダウンロード
ui-transfers-upload = アップロード
ui-transfers-action-pause = 一時停止
ui-transfers-action-resume = 再開
ui-transfers-action-prioritize = 最優先にする
ui-transfers-action-retry = 再試行
ui-transfers-action-remove = 取り除く
ui-transfers-action-reveal = Finder に表示
    .windows = エクスプローラーで表示
    .linux = ファイルマネージャーで表示
ui-transfers-action-copy-path = リモートパスをコピー
ui-transfers-running-count =
    { $n ->
       *[other] 進行中 { $n } 件
    }
ui-transfers-parallel = 同時転送
ui-transfers-parallel-n =
    { $n ->
       *[other] 同時転送 { $n } 件
    }
ui-transfers-rate = 速度制限
ui-transfers-rate-none = 速度制限なし
ui-transfers-rate-n =
    { $n ->
       *[other] 上限 { $n } MB/s
    }
ui-transfers-conflict = 同名ファイル
ui-transfers-conflict-ask = 確認する
ui-transfers-conflict-overwrite = 置換
ui-transfers-conflict-skip = スキップ
ui-transfers-pause-all = すべて一時停止
ui-transfers-resume-all = すべて再開
ui-transfers-clear-finished = 完了履歴を消去
ui-transfers-remaining = 転送待ち
ui-transfers-scope-all = すべて
ui-transfers-scope-running = 進行中
ui-transfers-scope-queued = 待機中
ui-transfers-scope-done = 完了
ui-transfers-scope-failed = 失敗
ui-transfers-direction = 方向
ui-transfers-hosts = ホスト
ui-transfers-empty = 転送はありません
ui-transfers-no-match = 一致する転送なし
ui-transfers-detail = 詳細
ui-transfers-remote-directory = リモートディレクトリ
ui-transfers-local-directory = ローカルディレクトリ
ui-transfers-files = ファイル
ui-transfers-started = 開始
ui-transfers-finish = 完了予定
ui-transfers-speed-history = 速度 · 直近1分
ui-transfers-speed-current = 現在 { $speed }
ui-transfers-speed-average = 平均 { $speed }
ui-transfers-same-host = このホストの他の転送
ui-transfers-protocol = プロトコル
ui-transfers-protocol-sftp = SFTP
ui-transfers-resume = 途中から再開
ui-transfers-resume-supported = 対応
ui-transfers-check = 検証
ui-transfers-check-size = サイズ比較
ui-transfers-check-sha256 = サイズ比較 · SHA-256
ui-transfers-after = 完了時
ui-transfers-notify = システム通知
ui-transfers-skipped = スキップ済み
ui-transfers-failures = 失敗したファイル
ui-transfers-conflict-changed = ホスト上のファイルが変わった可能性があります
ui-transfers-conflict-existing = 既存のファイル
ui-transfers-conflict-incoming = アップロードするファイル
ui-transfers-conflict-rest = この転送の残りの競合にも適用
ui-transfers-conflict-more =
    { $n ->
       *[other] ほか { $n } 件待機中
    }
ui-quit-busy-title = Rokan を終了しますか？
ui-group-new = 新規グループ
ui-group-rename = 名前を変更
ui-group-delete = グループを削除
ui-group-delete-confirm = このグループを削除しますか？
ui-delete = 削除
ui-global-search-placeholder = ホスト、コマンド、ファイルを検索
ui-search-empty = 一致なし
ui-search-hosts = ホスト
ui-search-commands = コマンド履歴
ui-search-files = 接続中のホストのファイル
ui-host-new = 新規ホスト
ui-host-import = インポート
ui-columns = 列
ui-columns-grouped = グループ別に表示
ui-columns-reset = 標準の列に戻す
ui-more = その他
ui-hosts-filter-alerting = アラート
ui-hosts-refresh = 更新
ui-hosts-list = リスト
ui-hosts-matrix = マトリックス
ui-hosts-topology = トポロジー
ui-host-last-connected = 最終接続 { $when }
ui-group-collapse = グループを折りたたむ
ui-group-expand = グループを展開
ui-hosts-no-match = 一致するホストなし
ui-hosts-no-match-note = 「{ $filter }」に名前が「{ $query }」を含むホストはありません。
ui-host-status-connected = 接続済み
ui-host-status-idle = 未接続
ui-host-status-sessions =
    { $n ->
       *[other] 接続済み · { $n } セッション
    }
ui-host-sessions-n =
    { $n ->
       *[other] セッション { $n }
    }
ui-host-delete-confirm = 「{ $name }」を削除しますか？
ui-host-action-connect = 接続
ui-host-action-edit = 編集
ui-host-action-duplicate = ホストを複製
ui-host-action-favorite = お気に入りに追加
ui-host-action-unfavorite = お気に入りから削除
ui-host-action-pin = メニューバーに固定
    .windows = タスクトレイに固定
    .linux = タスクトレイに固定
ui-host-action-unpin = メニューバーから固定解除
    .windows = タスクトレイから削除
    .linux = タスクトレイから削除
ui-host-action-copy-address = アドレスをコピー
ui-host-action-move = グループに移動
ui-host-action-delete = 削除
ui-host-action-disconnect = 切断
ui-host-action-forward = 転送
ui-host-action-forward-to = 別のホストへ転送…
ui-host-detail = ホストの詳細
ui-host-detail-cpu =
    { $n ->
       *[other] { $n } コア
    }
ui-host-detail-kernel = カーネル
ui-host-detail-jump = 踏み台ホスト
ui-host-detail-jump-none = なし
ui-group-none = グループなし
ui-editor-title-new = 新規ホスト
ui-editor-title-edit = ホストを編集
ui-editor-section-basic = 基本情報
ui-editor-section-auth = ログイン方法
ui-editor-section-network = ネットワーク
ui-editor-section-session = セッション
ui-editor-section-hostkeys = ホスト検証
ui-editor-section-deployments = 公開鍵の配布
ui-editor-section-forwards = ポート転送
ui-editor-forwards-note = 変更はすぐに保存されます
ui-editor-forwards-none = 転送設定なし
ui-editor-forwards-after-save = ホストを保存すると利用できます
ui-editor-forwards-add = 転送を追加
ui-editor-name = 名前
ui-editor-group = グループ
ui-editor-group-none = グループなし
ui-editor-host = ホストアドレス
ui-editor-port = ポート
ui-editor-user = ユーザー名
ui-editor-tags = タグ
ui-editor-notes = メモ
ui-editor-auth-add = ログイン方法を追加
ui-auth-password = パスワード
ui-auth-agent = ローカルの ssh-agent
ui-auth-agent-path = ローカルの ssh-agent のソケット
ui-auth-keyboard = キーボード対話式
ui-editor-password-saved = 保存済み
ui-editor-password-clear = 保存済みパスワードを消去
ui-editor-password-cleared = 保存済みパスワードが消去されます
ui-editor-proxy-password-cleared = 保存済みプロキシパスワードが消去されます
ui-editor-jump = 踏み台ホスト
ui-editor-jump-add = 踏み台ホストを追加
ui-editor-proxy = プロキシ
ui-editor-proxy-host = プロキシホスト
ui-editor-connection = 接続
ui-editor-hostkeys-none = ホスト鍵なし
ui-editor-deployments-none = 配布記録なし
ui-editor-keepalive = キープアライブ間隔
ui-editor-encoding = 文字コード
ui-editor-startup = 起動コマンド
ui-editor-forward-agent = ローカルの ssh-agent を転送
ui-editor-forward-agent-note = 接続中、ホストからローカルの ssh-agent の鍵を使用できます
ui-editor-shell-integration = シェル連携
ui-editor-shell-integration-note = Rokan の連携スクリプトでホストのシェルを起動し、現在のディレクトリと各コマンドの開始・終了位置を認識します。bash、zsh、fish に対応します。開始直後にセッションが終了する場合はオフにしてください。
ui-editor-keep = セッション保持
ui-editor-keep-help = ホストの Rokan エージェントがターミナルのセッションを保持します。タブを閉じたりアプリを終了したり、接続が切れたりしても、次回接続時に再開できます。
ui-editor-test = 接続テスト
ui-close = 閉じる
ui-editor-mode = 編集モード
ui-editor-mode-simple = 基本
ui-editor-mode-advanced = 詳細
ui-editor-host-note = user@host:port をペースト
ui-editor-address-password = パスワードはアドレスではなく認証欄に入力してください
ui-editor-address-user = @ の前にユーザー名がありません
ui-editor-address-port = ポートは数値で指定してください
ui-editor-address-host = 角括弧と追加のコロンは IPv6 アドレスでのみ使用できます
ui-editor-name-note = 空欄の場合はホストアドレスを使用
ui-editor-password-note = 認証情報保管庫に保存
ui-editor-auth-key = SSH 鍵
ui-editor-keys-none = 鍵なし
ui-editor-auth-advanced = 詳細モードで開く
ui-editor-clear-confirm = 保存済みのパスワードを消去して保存しますか？
ui-editor-test-ok = テスト成功
ui-proxy-none = 使用しない
ui-move-up = 上へ
ui-move-down = 下へ
ui-move-left = 左へ
ui-move-right = 右へ
ui-remove = 取り除く
ui-move-up-named = { $name } を上に移動
ui-move-down-named = { $name } を下に移動
ui-remove-named = { $name } を取り除く
ui-list-position =
    { $index ->
       *[other] { $index } / { $count }
    }
ui-save = 保存
ui-save-connect = 保存して接続
ui-discard-confirm = 変更を破棄しますか？
ui-discard = 破棄
ui-keep-editing = 編集を続ける
ui-hostkey-remove-confirm = このホスト鍵を削除しますか？
ui-deploy-resume = 再確認して再開
ui-deploy-verify = 検証
ui-deploy-redeploy = 再配布
ui-deploy-revoke = 失効
ui-deploy-revoke-resume = 失効処理を再開
ui-deploy-revoke-confirm = この配布を失効させますか？
ui-deploy-revoke-manual = 手動確認で失効させますか？
ui-delete-revoke-title = 削除前に失効させますか？
ui-delete-revoke-then-delete = 失効してから削除
ui-delete-revoke-local-only = ローカル記録のみ削除
ui-delete-revoke-keeps = ローカル記録のみ削除するとホスト上の公開鍵は残ります
ui-delete-revoke-unavailable = 自動失効は利用できません。ホストの公開鍵を手動で確認してください。
ui-delete-revoke-cancelled = 失効処理をキャンセルしました。ローカル記録と鍵は残っています。
ui-delete-revoke-done = 失効済み
ui-delete-revoke-remaining = 未失効
ui-import-title = ホストをインポート
ui-import-read-only = 元のファイルは変更されません
ui-import-source = 読み込み元
ui-import-source-ssh = SSH 設定ファイル
ui-import-source-csv = CSV 表
ui-import-choose = パスを選択…
ui-import-overwrite = 上書き
ui-import-create-n =
    { $n ->
       *[other] 新規 { $n } 件
    }
ui-import-overwrite-n =
    { $n ->
       *[other] 上書き { $n } 件
    }
ui-import-ready-n =
    { $n ->
       *[other] インポート可能 { $n } 件
    }
ui-import-existing-n =
    { $n ->
       *[other] 既存 { $n } 件
    }
ui-import-total-n =
    { $n ->
       *[other] 設定 { $n } 件
    }
ui-import-unsupported-n =
    { $n ->
       *[other] インポート不可 { $n } 件
    }
ui-import-selected =
    { $n ->
       *[other] 選択中 { $n } 件 · インポート可能 { $total } 件
    }
ui-import-encrypted = インポートしたログイン情報は暗号化して保存します
ui-import-section =
    { $n ->
       *[other] { $group } { $n }
    }
ui-import-address = アドレス
ui-import-duplicates = 既存のホスト
ui-import-duplicates-skip = スキップ
ui-import-duplicates-mixed = 一部上書き
ui-import-target = インポート先
ui-import-target-keep = グループ維持
ui-import-target-new = 新規グループ…
ui-import-target-name = グループ名
ui-import-ignored = 無視した項目：
ui-import-show-details = 詳細を表示
ui-import-hide-details = 詳細を隠す
ui-select-all = すべてを選択
ui-import-has-password = パスワード読み取り済み
ui-import-keys = 秘密鍵
ui-import-keys-n =
    { $n ->
       *[other] 秘密鍵 { $n } 件
    }
ui-import-passphrase = パスフレーズ
ui-import-unsupported = 非対応
ui-import-report = インポート完了
ui-import-password-failed = 再入力が必要なパスワード
ui-done = 完了
ui-settings-keys = ホストと SSH 鍵
ui-key-generate = 鍵を生成
ui-key-import = 秘密鍵をインポート
ui-key-name = 名前
ui-key-file = ファイルを選択…
ui-key-file-too-large = ファイルが 1 MiB を超えています
ui-key-passphrase = パスフレーズ
ui-key-algorithm = 種類
ui-key-fingerprint = 指紋
ui-key-used-by = 使用ホスト
ui-key-unused = 未使用
ui-keys-title = ホストと SSH 鍵
ui-known-hosts = 信頼済みホスト
ui-keys-root = マスターキー
ui-keys-root-stored = システムのキーチェーンに保存
    .windows = Windows 資格情報マネージャーに保存
    .linux = システムのキーリングに保存
ui-keys-root-protected = ロック用パスワードで保護
ui-keys-root-unprotected = ロック用パスワード未設定
ui-keys-records = 記録
ui-key-state = 状態
ui-key-created = 作成日
ui-key-state-weak = 鍵ポリシーを満たしていません
ui-key-state-pending = 未配布
ui-key-no-export = エクスポート不可
ui-known-host = ホスト
ui-known-host-used-by = 関連ホスト
ui-known-host-added = 初回信頼日
ui-known-host-remove = 信頼を解除
ui-known-host-remove-confirm = 「{ $host }」の信頼を解除しますか？
ui-known-host-remove-note = 次回接続時にホストの指紋を再確認します。保存済みのホストには影響しません。OpenSSH の信頼記録は引き続き適用される場合があります。
ui-known-hosts-empty = 信頼済みホストなし
ui-key-public = 公開鍵
ui-key-copy = 公開鍵をコピー
ui-key-deploy-target = 配布先
ui-key-deploy = 配布
ui-key-deployments = 配布記録
ui-key-rename = 名前を変更
ui-key-delete = 鍵を削除
ui-key-delete-confirm = この鍵を削除しますか？
ui-create = 作成
ui-prompt-hostkey-title = ホストの指紋を確認
ui-prompt-password-title = パスワード
ui-prompt-auth-title = 認証
ui-prompt-trust = 信頼して接続
ui-prompt-submit = 続ける
ui-prompt-more-n =
    { $n ->
       *[other] ほか { $n } 件保留中
    }
ui-hostkey-details = 詳細を表示
ui-hostkey-known = 以前の指紋
ui-hostkey-presented = 新しい指紋
ui-hostkey-replace = 置換して信頼
ui-hostkey-trust = このホスト鍵を信頼
ui-hostkey-fingerprint = 指紋
ui-banner-dismiss = 閉じる
ui-forwards-scope-all = すべて
ui-forwards-scope-running = 実行中
ui-forwards-scope-stopped = 停止中
ui-forwards-scope-failed = 起動失敗
ui-forwards-running-count =
    { $n ->
       *[other] 実行中 { $n } 件
    }
ui-forward-new = 新規ポート転送
ui-forwards-stop-all = すべて停止
ui-forwards-stop-all-confirm = すべてのポート転送を停止しますか？
ui-forwards-stop-all-note = { $names } を停止すると、これらのポートを通る接続が切断されます。
ui-forwards-empty = 転送設定なし
ui-forwards-no-match = 一致する転送なし
ui-clear-filter = 絞り込みを解除
ui-forward-kind-local = ローカル転送
ui-forward-kind-remote = リモート転送
ui-forward-kind-dynamic = 動的プロキシ
ui-forward-about-local = リモートのサービスをローカルポートに割り当てます。この Mac からホストのデータベースを使う場合などに利用します。
    .windows = リモートのサービスをローカルポートに割り当てます。この PC からホストのデータベースを使う場合などに利用します。
    .linux = リモートのサービスをローカルポートに割り当てます。このコンピューターからホストのデータベースを使う場合などに利用します。
ui-forward-about-remote = ローカルポートをリモートホストに公開します。ホストからこの Mac の開発用サービスにアクセスできます。
    .windows = ローカルポートをリモートホストに公開します。ホストからこの PC の開発用サービスにアクセスできます。
    .linux = ローカルポートをリモートホストに公開します。ホストからこのコンピューターの開発用サービスにアクセスできます。
ui-forward-about-dynamic = ローカルに SOCKS5 プロキシを開きます。通過する通信はすべてこのホストが転送します。
ui-forward-title-edit = ポート転送を編集
ui-forward-kind = 種類
ui-forward-host = ホスト
ui-forward-host-placeholder = ホスト未選択
ui-forward-bind = 待受アドレス
ui-forward-bind-remote-note = ポートへのアクセス範囲はサーバーが決定します。空欄では全アドレスを要求します。
ui-forward-port = 待受ポート
ui-forward-target-host = 転送先ホスト
ui-forward-target-port = 転送先ポート
ui-forward-auto-start = SSH 接続時に自動で開始
ui-forward-node-local = ローカル
ui-forward-node-exit = 出口
ui-forward-node-remote = リモートホスト
ui-forward-action-start = 開始
ui-forward-action-stop = 停止
ui-forward-action-open = ブラウザで開く
ui-forward-open-failed = アドレスを開けません
ui-forward-delete-confirm = この転送を削除しますか？
ui-forwards-detail = 詳細
ui-forwards-sidebar-kinds = 種類
ui-forwards-sidebar-hosts = ホスト
ui-forward-detail-listen-local = ローカル待受アドレス
ui-forward-detail-listen-remote = 要求したリモート待受アドレス
ui-forward-detail-target = 転送先アドレス
ui-forward-detail-since = 稼働時間
ui-forward-detail-traffic = 総通信量
ui-forward-traffic-history = 通信量 · 5分
ui-forward-detail-open =
    { $n ->
       *[other] 現在の接続数 { $n }
    }
ui-forward-detail-events = アクティビティ
ui-forward-detail-access = アクセス可能な端末
ui-forward-access-local = この Mac のみ
    .windows = この PC のみ
    .linux = このコンピューターのみ
ui-forward-access-server = サーバーが決定
ui-forward-reconnect-note = 転送を一時停止し再接続時に再開
ui-yes = はい
ui-no = いいえ

ui-root-change-title = マスターキーを変更
ui-root-change-note = 確認前にこの24語を保存してください。確認前ならウインドウを閉じてキャンセルできます。確認後は変更が完了するまでお待ちください。以前のバックアップを開くには元の単語が必要です。
ui-root-change-progress = マスターキーを変更中…
ui-root-change-mark-failed = 新しいマスターキーは有効です。Rokan は復旧キーをバックアップ済みとして記録できませんでした。再試行では状態のみ保存します。
ui-root-change-retry = バックアップ状態の保存を再試行
ui-root-change-confirm = 保存済み、マスターキーを変更
ui-root-change-complete = マスターキーを変更しました。新しい復旧キー用にバックアップを再度エクスポートしてください。
ui-root-change-export = 新規バックアップをエクスポート…
ui-root-change-restart-title = Rokan を開き直してください

activity-connected = { $name } に接続しました
activity-disconnected = { $name } を切断しました
activity-failed = { $name } に接続できませんでした
activity-bell = { $name } · ターミナルベル
activity-cpu-raised = { $name } の CPU 使用率が上限を超えました
activity-cpu-cleared = { $name } の CPU 使用率が正常に戻りました
activity-memory-raised = { $name } のメモリ使用率が上限を超えました
activity-memory-cleared = { $name } のメモリ使用率が正常に戻りました
activity-disk-raised = { $name } のディスク使用率が上限を超えました
activity-disk-cleared = { $name } のディスク使用率が正常に戻りました
activity-upload-done = { $file } を { $name } にアップロードしました
activity-upload-failed = { $name } へのアップロード失敗
activity-download-done = { $name } からのダウンロード完了
activity-download-failed = { $name } からのダウンロード失敗
activity-detail-exit =
    { $code ->
       *[other] 終了コード { $code }
    }
activity-detail-usage =
    { $percent ->
       *[other] 使用率 { $percent }
    }
activity-detail-done = { $size }

tray-ssh-count =
    { $n ->
       *[other] 接続 { $n } 件
    }
tray-local-count =
    { $n ->
       *[other] ローカルターミナル { $n } 件
    }
tray-forwards-count =
    { $n ->
       *[other] ポート転送 { $n } 件
    }
tray-transfers-count =
    { $n ->
       *[other] 転送 { $n } 件
    }
tray-pinned-count =
    { $n ->
       *[other] 固定ホスト { $n } 台
    }
tray-counts-list = { $left }、{ $right }
tray-quit-message = 実行中の項目は { $summary } です。Rokan を終了するとすべて終了します。
tray-quit-message-transfers = { tray-quit-message } 未完了の転送はキャンセルされます。
tray-quit-unsaved = 未保存のファイル：{ $names }。終了すると変更は失われます。

ui-tray-label = Rokan
ui-tray-label-attention = Rokan の確認が必要です
ui-tray-label-locked = Rokan はロックされています
ui-tray-sessions =
    { $n ->
       *[other] 接続中 { $n } 件
    }
ui-tray-notification = 新しい通知
ui-tray-reconnecting = 再接続中
ui-tray-disconnected = 切断済み
ui-tray-more =
    { $n ->
       *[other] ほか { $n } 件…
    }
ui-tray-idle = アクティビティなし
ui-tray-open = メインウインドウを表示

pin-limit = 固定できるホストは4台までです。
pin-metrics = 異なる指標を1～3個選択してください。
pin-key-unknown = ターミナルを開いて未知のホスト鍵を確認してください。
pin-key-changed = ホスト鍵が変更または失効しました。再接続前に確認してください。
pin-key-undecidable = ホスト鍵を検証できませんでした。
pin-interaction = このホストへの接続には対話式ログインが必要です。
pin-failed = ホストに接続できませんでした。
background-retrying = 接続できません。バックグラウンドで再試行しています。

ui-pin-ordinal =
    { $n ->
       *[other] 固定ホスト { $n }
    }
ui-pin-connecting = 接続中
ui-pin-needs-trust = 信頼の確認が必要です
ui-pin-disk = ディスク
ui-pin-cpu-trend = CPU · 3分
ui-pin-unpin = 固定解除
ui-settings-menubar = メニューバー
ui-settings-tray = タスクトレイ
ui-pin-servers = 固定ホスト
ui-pin-add = ホストを追加
ui-pin-add-placeholder = ホストを選択…
ui-pin-limit-hint = 固定できるホストは4台までです。
ui-pin-style = アイコンのスタイル
ui-pin-bars = バー
ui-pin-rings = リング
ui-pin-number = 数値
ui-pin-show-names = 短い名前を表示
ui-pin-hide-when-locked = ロック中は非表示
ui-pin-hide-default = ホスト固定中は Rokan アイコンを非表示
ui-shot-buttons = ボタン
ui-shot-primary = 主要
ui-shot-secondary = 副次
ui-shot-text = テキスト
ui-shot-danger = 危険
ui-shot-delete = ホストを削除
ui-shot-default = 標準
ui-shot-hover = ホバー
ui-shot-pressed = 押下中
ui-shot-focus = キーボードフォーカス
ui-shot-disabled = 無効
ui-shot-controls = アイコンボタン、スイッチ、チェックボックス
ui-shot-badge = 通知あり
ui-shot-open = 展開済み
ui-shot-closed = 折りたたみ済み
ui-shot-absent = このページでは利用不可
ui-shot-unchecked = 未選択
ui-shot-checked = 選択済み
ui-shot-mixed = 一部選択
ui-shot-tabs = タブとセグメント
ui-shot-disk-usage = ディスク使用量
ui-shot-container-list = コンテナ一覧
ui-shot-nginx-status = nginx の状態
ui-shot-nginx-log = nginx エラーログ
ui-shot-update-packages = パッケージ一覧を更新
ui-shot-panels = パネル
ui-shot-bell = prod-web-01 · claude · ターミナルベル
ui-shot-usage = prod-db-01 · /var 使用率 91%
ui-shot-connected = prod-web-01 に接続しました
ui-shot-key = SSH 鍵 id_ed25519
ui-shot-forward = 転送開始 8080 → prod-web-01:8080
ui-shot-disconnected = test-worker-01 を切断しました
ui-shot-server-closed = サーバーが接続を終了しました
ui-shot-table = 表
ui-shot-production = 本番環境
ui-shot-system = システム
ui-shot-latency = 遅延
ui-shot-recent = 最終接続は4時間前
ui-host-never = 接続履歴なし
ui-shot-inputs = 入力とマーク
ui-shot-error = 入力が無効です
ui-shot-invalid = 有効なホスト名または IP アドレスを入力してください
ui-shot-near = しきい値付近
ui-shot-denied = 拒否済み
ui-shot-claude-ask = ヘルスチェックのタイムアウトを3秒から5秒に延ばし、テストを追加
ui-shot-claude-edited = 編集済み
ui-shot-claude-run = 実行済み
ui-shot-claude-commit = 変更をコミットしますか？
ui-shot-claude-choices = 1. はい   2. はい、次回から確認しない   3. いいえ
ui-menu-check-updates = アップデートを確認…
ui-menu-install-update = { $version } をインストールして再起動…
ui-settings-about = このアプリについて
ui-about-version = バージョン { $version }
ui-settings-updates = アップデート
ui-update-check = アップデートを確認
ui-update-to = { $version } にアップデート
ui-update-install = インストールして再起動
ui-update-checking = 確認中…
ui-update-up-to-date = 最新バージョンです
ui-update-downloading = { $version } をダウンロード中…
ui-update-ready = { $version } をダウンロード済み
ui-update-button = アップデート
ui-update-failed = { $version } へのアップデートに失敗しました。クリックで再試行
ui-update-hide = 3 日間非表示
ui-update-hidden = アップデートの表示を 3 日間隠しました。設定の「このアプリについて」から引き続き利用できます
ui-update-move = 自動更新を有効にするには Rokan をアプリケーションフォルダに移動してください
ui-update-install-required = 自動更新を有効にするには、インストーラーで Rokan をインストールしてください
ui-update-off = このビルドでは更新できません
ui-update-system = { $version } を利用できます。システムのソフトウェアアップデートでインストールしてください
ui-update-auto-download = アップデートを自動ダウンロード
ui-update-auto-download-hint = バックグラウンドでダウンロードし、準備ができたらこことアプリメニューに通知します。Rokan 終了時または「インストールして再起動」をクリックしたときにインストールします。
    .windows = バックグラウンドでアップデートをダウンロードし、Rokan の終了時にインストールします。ここからインストールして Rokan を再起動することもできます。
    .linux = バックグラウンドでアップデートをダウンロードし、Rokan の終了時にインストールします。ここからインストールして Rokan を再起動することもできます。
ui-release-notes = リリースノート
ui-release-notes-current = このバージョンの変更点
ui-release-notes-new = { $version } の変更点
ui-release-notes-missing = このビルドには含まれていません
ui-update-relaunch-title = アップデートをインストールして再起動しますか？
ui-update-relaunch-busy =
    { $transfers ->
       *[other] 転送中 { $transfers } 件、ローカルターミナル { $local } 件。再起動すると転送が中断され、ローカルターミナルが閉じます。
    }
ui-update-relaunch = 再起動
ui-chart-seconds-ago =
    { $n ->
       *[other] { $n }秒前
    }
ui-command-history-button = コマンド履歴
ui-monitor-other-interfaces = その他のネットワークインターフェイス
ui-monitor-processes-by = { $column } で並べ替え
ui-activity-alerts-count =
    { $n ->
       *[other] アラート { $n } 件
    }
ui-monitor-range = 期間
ui-host-delete-note = 保存済みのホスト設定を削除します。取り消せません。
ui-host-resources = リソース
ui-host-by-cpu = CPU 使用率順
ui-host-disk-help = マウントポイント間の最大使用率
ui-host-transfer-count =
    { $n ->
       *[other] 進行中 { $n } 件
    }
ui-columns-visible = 表示する列
ui-columns-fixed = 常に表示
ui-import-warnings = インポート時の警告
ui-host-connecting = 接続を確立中
ui-host-reconnecting =
    { $attempt ->
       *[other] 再接続中 · { $attempt } 回目 · { $secs }秒後に再試行
    }
ui-host-stop = 再試行を停止
ui-host-login-failed = ログイン失敗
ui-host-login-edit = ホストを編集…
ui-host-failed = 接続失敗
ui-host-key-changed = ホスト鍵が変わりました
ui-host-key-review = 鍵を確認
ui-host-columns = 表示する列 · ドラッグで並べ替え
ui-host-size-columns = 列幅を自動調整
ui-monitor-cores = コア別
monitor-read-timeout = 計測がタイムアウトしました。
monitor-no-reading = ホストから有効な値が返されませんでした。
ui-monitor-updating = 更新中
ui-monitor-stale = データが古くなっています
ui-monitor-unavailable = データを取得できません
ui-monitor-error = 元のエラー
ui-monitor-source = データソース
ui-monitor-load-minute = 1分間の負荷
ui-login-address = アドレス
ui-login-attempted = 試したログイン方法
ui-login-available = 利用可能なログイン方法
ui-login-server = サーバーの応答
ui-login-raw = 元のエラー
ui-login-copy = 詳細をコピー
ui-empty-hosts-note = ホストを作成するか SSH 設定ファイルからインポートしてください。新しい Mac ではバックアップファイルやクラウドから復元できます。
    .windows = SSH 設定ファイルからホストをインポートできます。
    .linux = ホストを作成するか SSH 設定ファイルからインポートしてください。新しいコンピューターではバックアップファイルやクラウドから復元できます。
ui-empty-hosts-import = SSH 設定からインポート…
ui-search-select = 選択
ui-search-open = 開く
ui-replace-title = 「{ $name }」を置換しますか？
ui-monitor-limits = 警告しきい値
ui-search-current = 現在のホスト
ui-search-ranked = ホスト · 遅延の小さい順
ui-search-actions = 操作
ui-search-terminal = ターミナルを開く
ui-search-address = アドレス { $address } を使用
ui-search-create = { $address } のホストを作成
ui-search-connect = { $name } に接続
ui-search-host-terminal = { $name } でターミナルを開く
ui-search-fill = コマンドバーに挿入
ui-search-nothing = 「{ $query }」に一致する項目なし
ui-filter-note = 別のキーワードを試すか絞り込みを解除してください。
batch-invalid = ホストの設定が変わった可能性があります。コマンドと選択したホストを確認し、再度確定してください。
batch-busy = 20件すべて実行中です。コマンドを停止するか完了をお待ちください。
batch-no-code = サーバーが終了ステータスを返さずにチャネルを閉じました。
ui-batch = 一括
ui-batch-exit = 一括実行を終了
ui-batch-selected =
    { $count ->
       *[other] 選択したホスト { $count } 台
    }
ui-batch-targets =
    { $count ->
       *[other] 対象ホスト · { $count } 台
    }
ui-batch-first = 先に接続
ui-batch-hint = オフラインのホストには実行前に接続します。
ui-batch-limit = 各ホストのログインユーザーとして実行します。制限時間は60秒です。
ui-batch-clear = 選択解除
ui-batch-command = コマンドを入力
ui-batch-run =
    { $count ->
       *[other] 選択したホストで実行（{ $count } 台）
    }
ui-batch-confirm =
    { $count ->
       *[other] 選択したホストで実行しますか？（{ $count } 台）
    }
ui-batch-note = 各ホストのログインユーザーとして実行します。取り消せません。下の実行結果を確認してください。
ui-batch-execute = 実行
ui-batch-results = 実行結果
ui-batch-summary =
    { $count ->
       *[other] ホスト { $count } 台 · 成功 { $ok } · 失敗 { $failed } · 実行中 { $active }
    }
ui-batch-retry = 失敗分を再試行
ui-batch-copy = すべてコピー
ui-batch-running = 実行中
ui-batch-timeout = タイムアウト（リモートでは実行中の可能性あり）
ui-batch-stopped = 停止（リモートでは実行中の可能性あり）
ui-batch-code =
    { $code ->
       *[other] 終了コード { $code }
    }
ui-batch-time =
    { $seconds ->
       *[other] { $seconds }秒
    }
ui-batch-truncated = 出力は 1 MB で切り詰めました
ui-batch-show =
    { $count ->
       *[other] すべて表示（{ $count } 行）
    }
ui-batch-collapse = 先頭5行を表示
ui-batch-history = 最近の実行
ui-batch-select = { $name } を選択
quick-invalid = 有効な名前とコマンドを入力してください。
quick-group-mismatch = コマンドは同じグループ内でのみ並べ替えできます。
quick-missing = このコマンドは既にありません。
ui-quick = クイックコマンド
ui-quick-manage = クイックコマンドを管理…
ui-quick-add = 新規クイックコマンド
ui-quick-command = コマンド
ui-quick-order = コマンドパネルでドラッグして並べ替えます。
ui-quick-edit = 「{ $name }」を編集
ui-quick-help = 「挿入」は現在のペインにコマンドを入力し、「すぐに実行」は続けて Return を送信します。入力同期中はすべての受信ペインに送信します。
    .windows = 「挿入」は現在のペインにコマンドを入力し、「すぐに実行」は続けて Enter を送信します。入力同期中はすべての受信ペインに送信します。
    .linux = 「挿入」は現在のペインにコマンドを入力し、「すぐに実行」は続けて Enter を送信します。入力同期中はすべての受信ペインに送信します。
ui-quick-modified = 変更日 { $date }
ui-quick-delete = 「{ $name }」を削除しますか？
ui-quick-delete-note = 保存済みのコマンドを削除します。取り消せません。
ui-quick-name-required = 名前を入力してください。
ui-quick-command-required = コマンドを入力してください。
widgets-invalid = 監視レイアウトに不明または重複した項目があります。
ui-widgets-edit = 監視レイアウトを編集
ui-widgets-add = 指標を追加
ui-widgets-reset = 標準配置に戻す
ui-widgets-bar = バー
ui-widgets-ring = リング
ui-widgets-line = 折れ線
ui-widgets-value = 数値
ui-widgets-remove = { $name } を取り除く
ui-widgets-latency = 遅延
ui-widgets-rate = 直近3分の最大値に対する比率
tray-batches-count =
    { $n ->
       *[other] 一括実行中 { $n } 件
    }
ui-update-batches =
    { $n ->
       *[other] 一括実行中 { $n } 件。リモートコマンドは実行が続く場合があります。
    }
quick-read-error = クイックコマンドをすべて読み込めませんでした。元のデータを保持し、編集を無効にしました。
ui-login-no-banner = なし
ui-files-root = ルートディレクトリ
ui-files-ancestors = 隠し親ディレクトリを表示
ui-settings-interface = インターフェイス
ui-security-credentials = パスワードと復旧キー
ui-batch-output-note = 標準出力とエラーを到着順に表示します。ホストごとに最大 1 MB
ui-keys-tab = 鍵

containers-connecting = 接続中…
containers-loading = コンテナを読み込み中…
containers-unavailable = ホストを利用できません。再接続してください。
containers-not-installed = docker コマンドが見つかりません。Docker をインストールするとコンテナ、イメージ、ボリューム、ネットワークがここに表示されます。
containers-denied = Docker へのアクセスが拒否され、パスワードなしの sudo も使えません。docker グループに参加後、再接続してください。メンバーには root 権限があります。
containers-daemon-down = docker.service は停止中です。
containers-no-compose = プロジェクトの管理には Docker Compose をインストールしてください。
containers-changed = コンテナが変わりました。更新された一覧を確認してください。
containers-invalid-env = 変数は NAME=value で入力してください。名前に空白は使えず、先頭に # は置けません。
containers-invalid-image = 有効なイメージ名を入力してください。
containers-invalid-output = Docker の応答が無効です。
containers-newline = 改行は使えません。マッピングや変数は個別に入力してください。
containers-nul = フィールドにヌル文字は使用できません。
containers-file-error = Compose ファイルを読み取れません。権限、UTF-8 形式、1 MiB のサイズ制限を確認してください。
containers-in-use = { $names } がこのボリュームを使用中です。削除前に { $names } を停止して削除してください。
containers-builtin = 組み込みネットワークは削除できません。
containers-no-dangling = 未使用のタグなしイメージはありません。
containers-cancelled = 取得をキャンセルしました。
containers-ended = 完了しました。
containers-exit =
    { $code ->
       *[other] Docker がコード { $code } で終了しました。
    }
containers-closed = リモートチャネルが終了コードなしで閉じました。
containers-route-changed = 接続が変更または切断されました。
containers-too-slow = 出力が速すぎるためストリームを閉じました。
containers-disconnected = SSH 接続が切れました。
containers-start = 開始
containers-stop = 停止
containers-restart = 再起動
containers-remove = コンテナを削除
containers-start-all = すべて開始
containers-stop-all = すべて停止
containers-restart-all = すべて再起動
containers-rebuild = 再ビルドして開始
containers-down = 停止して削除（down）
containers-remove-image = イメージを削除
containers-prune = クリーンアップ
containers-remove-volume = ボリュームを削除
containers-remove-network = ネットワークを削除
containers-run = コンテナを作成
containers-pull = イメージを取得
containers-stop-title = 「{ $name }」を停止しますか？
containers-stop-body = コンテナ内のサービスが停止します。
containers-remove-title = コンテナ「{ $name }」を削除しますか？
containers-remove-body = コンテナ、ファイルシステムの変更、ログを削除します。イメージ { $extra } は残ります。
containers-image-title = イメージ「{ $name }」を削除しますか？
containers-image-body = 使用中のコンテナはありません。削除すると最大 { $size } 解放されます。再使用には再取得が必要です。
containers-prune-title = タグなしイメージを整理しますか？
containers-prune-body = 以下のタグなしイメージは未使用です。削除すると最大 { $size } 解放されます。
containers-stop-all-title = 「{ $name }」の全コンテナを停止しますか？
containers-stop-all-body = 以下のコンテナが停止し、サービスが中断します。{ $extra }
containers-down-title = Compose プロジェクト「{ $name }」を停止して削除しますか？
containers-mounts-unknown = マウントを読み取れませんでした。匿名ボリュームは残ります。
containers-tag-body = 選択したタグのみ削除します。他のタグは残ります。最後のタグを削除するとイメージも削除される場合があります。
containers-down-body = docker compose down で { $extra } とプロジェクトのネットワークを停止・削除します。コンテナの書き込み可能な層とログは削除し、名前付きボリュームは残します。
containers-volume-title = ボリューム「{ $name }」を削除しますか？
containers-volume-body = ボリューム内のデータはすべて完全に削除されます。
containers-network-title = ネットワーク「{ $name }」を削除しますか？
containers-network-body = 再度使用するにはネットワークの再作成が必要です。

ui-container-add-env = 環境変数を追加
ui-container-add-mount = マウントを追加
ui-container-add-port = ポートマッピングを追加
ui-container-anonymous = 匿名ボリュームも削除
ui-container-attached = 接続中のコンテナ
ui-container-background = バックグラウンドで続行
ui-container-anonymous-mark = 匿名
ui-container-builtin = 組み込み
ui-container-check = 再確認
ui-container-choose = ホストを選択
ui-container-compose = Compose ファイル
ui-container-create = 作成して開始
ui-container-created = 作成日時
ui-container-dangling = タグなし
ui-container-unless = 手動停止しない限り再起動
ui-container-unless-short = 停止しない限り再起動（unless-stopped）
ui-container-always = 常に再起動
ui-container-never = 自動再起動しない
ui-container-failure = 失敗時に再起動
ui-container-passed = 合格
ui-container-starting = 確認中
ui-container-unhealthy = 異常
ui-container-interval =
    { $n ->
       *[other] { $n }秒ごとに確認
    }
ui-container-ip = IP アドレス
ui-container-limit = メモリ上限
ui-container-folder = ディレクトリ
ui-container-volume = ボリューム
ui-container-exited = { $time } 前に終了
ui-container-exit-code =
    { $code ->
       *[other] { $time } 前に終了（コード { $code }）
    }
ui-container-paused = 一時停止中
ui-container-starting-again = 再起動中
ui-container-created-state = 作成済み
ui-container-denied-user = { $user } は Docker にアクセスできません
ui-container-denied-hint = パスワードなしの sudo も使えません。{ $user } を docker グループに追加し、再接続してください。メンバーには root 権限が付与されます。
ui-container-no-config = このプロジェクトの Compose 設定ファイルはありません。
ui-container-denied = 権限がありません
ui-container-details = 詳細
ui-container-down = Docker サービスが停止しています
ui-container-driver = ドライバ
ui-container-empty = このホストにコンテナはありません
ui-container-empty-hint = 既存のイメージからコンテナを作成するか、先にイメージを取得してください。
ui-container-enter = コンテナのターミナルを開く
ui-container-enter-after = 作成後にターミナルを開く
ui-container-env = 環境変数
ui-container-failed = 接続失敗
ui-container-follow = 最新ログを追跡
ui-container-forward = ポートを転送
ui-container-frequency = 2秒ごとに更新
ui-container-health = ヘルスチェック
ui-container-healthy = 正常
ui-container-hide = 隠す
ui-container-name = 名前
ui-container-memory = メモリ
ui-container-image = イメージ
ui-container-images = イメージ
ui-container-install = インストールガイドを表示
ui-container-levels = すべてのログレベル
ui-container-location = 場所
ui-container-logs = ログ
ui-container-missing = { $host } に Docker がありません
ui-container-mount-map = マウント · ボリュームまたはホストパス → コンテナパス
ui-container-mounted = マウント先
ui-container-mounts = マウント
ui-container-networks = ネットワーク
ui-container-new-version = 新バージョンを取得
ui-container-no-health = ヘルスチェックなし
ui-container-port-map = ポートマッピング · ホスト → コンテナ
ui-container-ports = ポート
ui-container-preview = { $host } で実行するコマンド
ui-container-projects = Compose プロジェクト
ui-container-prune = タグなしイメージを整理…
ui-container-pulling = 取得中…
ui-container-readonly = 読み取り専用
ui-container-repo = リポジトリ:タグ
ui-container-repull = 再取得
ui-container-resources = リソース
ui-container-restart = 再起動ポリシー
ui-container-restarts = 再起動回数
ui-container-reveal = 表示
ui-container-run-image = イメージからコンテナを作成
ui-container-scope = 範囲
ui-container-search-logs = ログを検索
ui-container-size = サイズ
ui-container-standalone = 単独コンテナ
ui-container-status = 状態
ui-container-stop-pull = 取得を停止
ui-container-unmounted = 未マウント
ui-container-unused = 未使用
ui-container-update = 新規イメージを取得
ui-container-uptime = 稼働時間
ui-container-use = 使用状況
ui-container-used = 使用中
ui-container-users = このイメージを使うコンテナ
ui-container-view-compose = Compose ファイルを表示
ui-container-volumes = ボリューム

containers-invalid-resource = 名前を入力してください。各項目は1行、4096バイト以内です。
containers-create-volume = ボリュームを作成
containers-create-network = ネットワークを作成
containers-prune-system = 未使用リソースを整理
containers-system-title = 未使用の Docker リソースを整理しますか？
containers-system-body = 以下のリソースを停止中のコンテナの変更とログも含めて完全に削除します。ボリュームとタグ付きイメージは残ります。解放見込みは { $size } ですが、共有層により少なくなる場合があります。
containers-system-stopped = 停止中の全コンテナ
containers-system-networks = コンテナが使用していないネットワーク
containers-system-images = タグなしイメージ
containers-system-cache = 未使用のビルドキャッシュ
ui-container-image-created = イメージ作成日時
ui-container-command = 起動コマンド
ui-container-architecture = アーキテクチャ
ui-container-layers = レイヤー数
ui-container-default-command = 既定のコマンド
ui-container-workdir = 作業ディレクトリ
ui-container-subnet = サブネット
ui-container-optional-subnet = サブネット（任意）
ui-container-gateway = ゲートウェイ

ai-tier-read-only = 読み取り専用
ai-tier-full = コマンド実行
ai-port-in-use =
    { $port ->
       *[other] ポート { $port } は使用中です。別の MCP ポートを選択してください。
    }
ai-mcp-failed = MCP サーバーを起動できませんでした。
ai-socket-failed = コマンドラインサービスを起動できませんでした。
ai-invalid-id = 選択した項目の ID が無効です。

ui-ai-settings = AI 連携とアクセスキー
ui-ai-keys = アクセスキー
ui-ai-calls = 呼び出し履歴
ui-ai-clients = クライアント設定
ui-ai-services = ローカルサービス
ui-ai-mcp = MCP サーバー
ui-ai-cli = コマンドラインサービス
ui-ai-port = MCP ポート
ui-ai-port-hint = 1～65535 のポートを入力してください。
ui-ai-open = AI を開く
ui-ai-local = ローカルのみ · ツールの使用にはロック解除が必要です
ui-ai-listening = 待受中
ui-ai-stopped = 待受停止
ui-ai-new = 新規アクセスキー
ui-ai-edit = アクセスキーを編集
ui-ai-all = すべて
ui-ai-active = 有効
ui-ai-inactive = 無効
ui-ai-tier = 権限
ui-ai-scope = 許可範囲
ui-ai-future = 現在より後の日時を選択してください。
ui-ai-expires = 有効期限
ui-ai-last = 最終使用
ui-ai-count = 呼び出し
ui-ai-never = 無期限
ui-ai-expired = 期限切れ
ui-ai-revoked = 失効済み
ui-ai-revoke = 失効
ui-ai-revoke-title = 「{ $name }」を失効させますか？
ui-ai-revoke-note = キーを永久に無効にし、クライアントを切断します。
ui-ai-details = キーの詳細
ui-ai-key = アクセスキー
ui-ai-read = ホスト・指標・ファイル・サービス・コンテナ
ui-ai-run = ログインユーザーとして任意のコマンドを実行し、ファイルに書き込みます。
ui-ai-groups = グループ
ui-ai-hosts = ホスト
ui-ai-group-note = このグループの新しいホストも自動で許可されます。
ui-ai-groups-note = これらのグループとサブグループの新しいホストも自動で許可されます。
ui-ai-expires-on = 有効期限 { $date }
ui-ai-until = { $date } まで
ui-ai-run-as = ログインユーザー { $user } として任意のコマンドを実行し、ファイルに書き込みます。
ui-ai-selected =
    { $n ->
       *[other] 選択中 { $n } 件
    }
ui-ai-created = アクセスキーを作成しました
ui-ai-once = 今すぐキーをコピーしてください。このウインドウを閉じると再表示できません。
ui-ai-config = MCP 設定
ui-ai-copy-config = MCP 設定をコピー
ui-ai-copy-env = 環境変数をコピー
ui-ai-env = 環境変数
ui-ai-time = 時刻
ui-ai-host = ホスト
ui-ai-tool = 操作
ui-ai-args = 引数
ui-ai-result = 結果
ui-ai-duration = 所要時間
ui-ai-note = 引数は記録します。コマンド出力は保存しません。
ui-ai-completed = 成功
ui-ai-denied = 拒否
ui-ai-timeout = タイムアウト
ui-ai-cancelled = キャンセル済み
ui-ai-unknown = リモートの状態不明
ui-ai-failed = 失敗
ui-ai-empty = 一致する記録なし
ui-ai-no-keys = アクセスキーなし
ui-ai-clear = 履歴を消去
ui-ai-clear-title = 呼び出し履歴をすべて消去しますか？
ui-ai-clear-note = フィルタで非表示の行を含め、記録済みの呼び出しと引数をすべて削除します。
ui-ai-paused = アクセス一時停止中
ui-ai-resume = アクセスを再開
ui-ai-resume-title = ホスト設定の変更後にアクセスを再開しますか？
ui-ai-resume-note = 「{ $key }」から「{ $host }」に再びアクセスできるようになります。先に新しいホスト設定を確認してください。
ui-ai-move-title = これらのキーにアクセスを許可しますか？
ui-ai-move-note = このグループにホストを追加すると、次のキーにアクセス権が付与されます。{ $keys }
ui-ai-move = 続ける
ui-ai-cli-tool = コマンドラインツール
ui-ai-install-cli = コマンドラインツールをインストール
ui-ai-install-skill = スキルをインストール
ui-ai-install-other = ディレクトリを選択…
ui-ai-installed = インストール済み
    .windows = インストール済み。新しく開いたターミナルで有効になります。
ui-ai-admin = ターミナルでこのコマンドを実行してインストールしてください。保存先に既存のファイルがあれば上書きします。
ui-ai-overwrite-title = 既存の SKILL.md を置き換えますか？
ui-ai-overwrite-note = 加えた変更も含め、既存ファイルは上書きされます。
ui-ai-overwrite = 置換
ui-ai-setup-mcp = MCP サーバーを有効にしてキーを作成し、作成画面から Claude Code のコマンドまたは Codex の config.toml セクションをコピーしてください。
ui-ai-setup-cli = コマンドラインサービスを有効にし、キー作成時に表示される行で AI ツールの環境に ROKAN_KEY を設定してください。
ui-ai-skill = 既定のインストール先は ~/.agents/skills/rokan/ です。Claude Code は ~/.claude/skills を読みます。必要なら「ディレクトリを選択…」で指定してください。
    .windows = 既定のインストール先は ~\.agents\skills\rokan\ です。Claude Code は ~\.claude\skills を読みます。必要なら「ディレクトリを選択…」で指定してください。
ui-ai-copied = コピー済み
ai-env-changed = 元のファイルが変更されたか利用できません。ゴミ箱に移動する前に再インポートしてください。
    .windows = 元のファイルが変更されたか利用できません。ゴミ箱に移動する前に再インポートしてください。
    .linux = 元のファイルが変更されたか利用できません。ゴミ箱に移動する前に再インポートしてください。
ai-env-invalid-line =
    { $line ->
       *[other] { $line } 行目の環境変数の代入が無効です。
    }
ai-tool-secrets = プラットフォームシークレットを一覧表示
ai-tool-secret-env = シークレットを使ってローカル実行
ui-ai-platform-cloudflare = Cloudflare
ui-ai-platform-aws = AWS
ui-ai-platform-spaceship = Spaceship
ui-ai-platform-github = GitHub
ui-ai-platform-other = その他
ui-ai-secret-grant-note = ローカルコマンドは許可されたシークレットを平文で読み取れます。読み取り専用モードはリモート実行を制限します。
ui-ai-secrets = シークレット
ui-ai-secret-new = 新規プラットフォームシークレット
ui-ai-secret-edit = プラットフォームシークレットを編集
ui-ai-secret-empty = プラットフォームシークレットなし
ui-ai-secret-name-hint = 半角英小文字、数字、ハイフンで1～63文字。先頭にハイフンは使えません。
ui-ai-secret-name = 名前
ui-ai-secret-platform = プラットフォーム
ui-ai-secret-vars = 変数
ui-ai-secret-keys = 許可済みアクセスキー
ui-ai-secret-note = メモ
ui-ai-secret-var-hint = 英大文字、数字、アンダースコアで一意の名前を付けてください。先頭は英大文字またはアンダースコアです。
ui-ai-secret-var-name = 変数名
ui-ai-secret-value = 値
ui-ai-secret-add-var = 変数を追加
ui-ai-secret-show = 表示
ui-ai-secret-hide = 隠す
ui-ai-secret-copy = コピー
ui-ai-secret-import = .env からインポート…
ui-ai-secret-preview = 変数をプレビュー
ui-ai-secret-plaintext = 元のファイルには平文が残っています
ui-ai-secret-trash = ゴミ箱に移動
    .windows = ゴミ箱に移動
    .linux = ゴミ箱に移動
ui-ai-secret-delete = シークレットを削除
ui-ai-secret-delete-note = このシークレットの全変数を完全に削除します。
ui-ai-secret-delete-title = シークレット「{ $name }」を削除しますか？
ui-ai-secret-delete-impact = 以下のアクセスキーからこのシークレットにアクセスできなくなります。
ai-tool-hosts = ホスト一覧
ai-tool-stats = 指標を表示
ai-tool-ls = ディレクトリを一覧表示
ai-tool-cat = 読み取り
ai-tool-services = サービス一覧
ai-tool-service-logs = サービスログを表示
ai-tool-containers = コンテナ一覧
ai-tool-container-logs = コンテナログを表示
ai-tool-put = 書き込み
ai-unknown-tool = 不明なツール
ai-exit-code =
    { $code ->
       *[other] 終了コード { $code }
    }
ai-exit-unknown = 終了コード不明
ui-ai-mcp-off = MCP 設定を取得するには MCP サーバーを有効にしてください。
ui-ai-import-note = 選択したグループにホストをインポートすると、次のキーにアクセス権が付与されます。{ $keys }
ai-host-count =
    { $n ->
       *[other] ホスト { $n } 台
    }
ai-duration =
    { $seconds ->
       *[other] { $seconds }秒
    }
ai-reason-scope = 許可範囲外
ai-reason-locked = ロック中
ai-reason-ambiguous = 複数のホストが一致
ai-reason-busy = 同時実行数の上限に達しました
ai-reason-login = 対話式ログインが必要です
ai-reason-untrusted = 未信頼のホスト鍵
ai-reason-size = サイズ上限超過
ai-reason-arguments = 無効な引数
ai-reason-remote = リモートエラー
ai-reason-internal = 内部エラー
ai-desktop = デスクトップ
ai-desktop-none = 許可しない
ai-desktop-view = 表示のみ
ai-desktop-control = 表示と操作
ai-desktop-none-note = 画面の取得とウィンドウの読み取りはできません
ai-desktop-view-note = 画面の取得、ウィンドウの一覧表示、ボタンと文字の読み取り
ai-desktop-control-note = 表示に加えて、クリック、文字入力、ウィンドウの開閉
ai-desktop-warning = 画面の内容は AI クライアントに送信されます。機密情報が含まれる場合があります。
ai-desktop-hosts-note = 「AI によるデスクトップの使用を許可」がオンのホストでのみ有効です
ai-desktop-needs-run = 「コマンド実行」の権限が必要です
ai-can-run = 任意のコマンドの実行、ファイルへの書き込み
ai-can-view-desktop = デスクトップの表示：画面の取得、ウィンドウの読み取り
ai-can-control-desktop = デスクトップの操作：クリック、文字入力
ai-tool-windows = ウィンドウ一覧
ai-tool-screenshot = 画面を取得
ai-tool-elements = 画面要素を読み取り
ai-tool-wait = 画面の変化を待機
ai-tool-click = クリック
ai-tool-type = 文字入力
ai-tool-key = ショートカットキー
ai-tool-scroll = スクロール
ai-tool-drag = ドラッグ
ai-tool-hover = ポインタを移動
ai-tool-window = ウィンドウを管理
ai-tool-clipboard = クリップボードを使用
ai-tool-notify = 通知を送信
ai-tool-desktop = デスクトップを予約
ai-tool-job = バックグラウンドジョブ
ai-desktop-characters = { $n } 文字
ai-desktop-element = ボタン
ai-desktop-elements = 要素 { $n } 個
ai-desktop-screen = 画面全体
ai-desktop-region = 画面の一部
ai-desktop-halted = 停止
ai-action-open = 開く
ai-action-front = 最前面に移動
ai-action-move = 移動
ai-action-minimize = 最小化
ai-action-maximize = 最大化
ai-action-restore = 元に戻す
ai-action-close = 閉じる
ai-action-read = 読み取り
ai-action-write = 書き込み
ai-action-status = 状態を確認
ai-action-reserve = 予約
ai-action-release = 解放
ai-job-running = 実行中
ai-job-stopped = 停止済み
ai-job-may-run = コマンドがまだ実行中の可能性があります
ai-job-lost = 接続が切断されました
ai-reason-person = ほかの人が使用中
ai-reason-screen-locked = 画面ロック中
ai-reason-admin-window = 管理者のウィンドウ
ai-reason-no-desktop = デスクトップの権限なし
ai-reason-host-denied = ホストで未許可
ai-reason-stopped = ホスト側で停止済み
ai-reason-desktop-busy = ほかの AI が使用中
ai-reason-admin-prompt = 管理者の確認待ち
ai-reason-unreachable = デスクトップにアクセスできません
ai-reason-element-gone = 要素は無効です
ai-reason-window-gone = ウィンドウは閉じています
ai-reason-window-moved = ウィンドウが移動しました
ai-reason-window-minimized = ウィンドウは最小化されています
ai-reason-covered = ウィンドウが隠れています
ai-reason-input-ignored = プログラムが入力を受け付けません
ai-reason-not-responding = プログラムが応答しません
ai-reason-program-missing = プログラムが見つかりません
ai-reason-file-missing = ファイルが見つかりません
ai-reason-clipboard = クリップボードの内容は保護されています
ai-reason-helper = デスクトップヘルパーが停止中
ui-ai-status =
    { $keys ->
       *[other] アクセスキー { $keys } 件 · 本日の呼び出し { $calls } 件
    }

manage-needs-update = エージェントの更新が必要です
manage-mac-unsupported = macOS ではサービス管理、システムログ、ファイアウォール、セキュリティ、サイト、証明書はまだ利用できません
manage-user-unavailable = ユーザーサービスマネージャーを利用できません
manage-unavailable = 管理用接続を利用できません
manage-firewall-ssh-lockout =
    { $port ->
       *[other] このルールは現在の SSH 接続のポート { $port } を許可しています。削除により新規接続が遮断されると、60秒以内に自動で元に戻ります。
    }
manage-firewall-ssh-lockout-replace =
    { $port ->
       *[other] このルールは現在の SSH 接続のポート { $port } を許可しています。編集により新規接続が遮断されると、60秒以内に自動で元に戻ります。
    }
manage-firewall-reverted = このホストへの新規 SSH 接続に失敗したため変更を元に戻しました。
manage-firewall-reverted-others = このホストへの新規 SSH 接続に失敗したため、途中で行われた他の変更も含めて元に戻しました。
manage-firewall-revert-failed = ファイアウォールルールを復元できません。この接続を維持してファイアウォールを確認してください。
manage-firewall-not-applied = ファイアウォールの変更を適用できませんでした。
manage-firewall-conflict = ファイアウォールルールが変わりました。一覧を更新してください。
manage-firewall-invalid = ファイアウォールルールまたは要求が無効です。
manage-firewall-add = ルールを追加
manage-firewall-replace = ルールを編集
manage-firewall-delete = ルールを削除
manage-firewall-enable = ファイアウォールを有効化
manage-firewall-disable = ファイアウォールを無効化
manage-firewall-retry = 復元を再試行
manage-firewall-allow = 許可
manage-firewall-deny = 拒否
manage-firewall-reject = 応答して拒否
manage-firewall-limit = 制限
manage-firewall-drop = 破棄
manage-firewall-all = すべて
manage-firewall-source = 送信元 { $source }
manage-firewall-scan = スキャン元
manage-firewall-database = 内部データベース
manage-firewall-backup-ssh = 予備 SSH ポート
manage-busy = エージェント使用中
ui-manage-binary-log = バイナリファイルは表示できません。
manage-timeout = 操作がタイムアウトしました
manage-invalid = 無効なスケジュールまたは要求
manage-conflict = 定期タスクが変わりました。再読み込みしてください。
manage-changed = ホストの状態が変わりました。ページを更新してください。
manage-not-found = 項目が見つかりません
manage-start = 開始
manage-stop = 停止
manage-restart = 再起動
manage-reload = 再読み込み
manage-enable = 有効にする
manage-disable = 無効にする
manage-field-newline = コマンドとコメントに改行は使えません
manage-enable-timer = タイマーを有効化
manage-disable-timer = タイマーを無効化
manage-run = 今すぐ1回実行
manage-save = 定期タスクを保存
manage-rollback = このバージョンに戻す…
manage-sync-orders = 注文を同期
activity-management-done = { $name } · { $action } · { $target } · 完了
activity-management-failed = { $name } · { $action } · { $target } · 失敗

ui-manage-services = サービス
ui-manage-cron = 定期タスク
ui-manage-logs = ログ
ui-manage-all = すべて
ui-manage-checking = エージェントを確認中…
manage-last-connected = 最終接続 { $when }。サービス、定期タスク、ログの管理には接続してください。
manage-denied = このアカウントにはまだエージェントの使用権限がありません
manage-denied-note = 別のアカウントが { $name } にエージェントをインストールしました。管理ページを使うにはこのアカウントを承認してください。
manage-no-init = { $name } は systemd を使用していないため、エージェントをインストールできず管理機能を利用できません。
manage-not-connected = { $name } は切断されています
manage-not-installed = { $name } にエージェントがありません
manage-mac-install-note = エージェントでこの Mac の監視、定期タスクの管理、ログファイルの閲覧ができます。
manage-install-note = エージェントでサービス、定期タスク、ログを管理します。
ui-manage-install = エージェントをインストール
manage-unsupported = このホストはエージェントに未対応です
manage-terminal = ターミナルを開く
manage-connect = 接続
ui-manage-running = 実行中
ui-manage-failed = 失敗
ui-manage-stopped = 停止中
ui-manage-exited = 終了
ui-manage-enabled = 有効
ui-manage-disabled = 無効
ui-manage-paused = 休止
ui-manage-static = 静的
ui-manage-manual = 手動
ui-manage-search-services = サービスを検索
ui-manage-refresh = 5秒ごとに更新
ui-manage-name = 名前
ui-manage-status = 状態
ui-manage-startup = 自動起動
ui-manage-description = 説明
ui-manage-system-services = システムサービス
ui-manage-user-services = ユーザーサービス
ui-manage-stop-title = 「{ $unit }」を停止しますか？
ui-manage-stop-service = サービスを停止
ui-manage-disconnect-warning = 切断の可能性があります
ui-manage-ssh-stop-note = { $name } は新規 SSH 接続を受け付けなくなります。復旧にはホストのコンソールへのアクセスが必要です。
ui-manage-main-process = メインプロセス
ui-manage-started = 起動時刻
ui-manage-memory = メモリ
ui-manage-unit-file = ユニットファイル
ui-manage-recent = 最近のログ
ui-manage-view-logs = ログで表示
ui-manage-search-command = コマンドを検索
ui-manage-new = 新規定期タスク
manage-cron-minute = 分
manage-cron-hour = 時
manage-cron-day = 日
manage-cron-month = 月
manage-cron-weekday = 曜日
manage-cron-zero-step =
    { $index ->
       *[other] 項目 { $index }（{ $name }）の間隔は正の値にしてください。現在値 { $value }。
    }
manage-cron-reversed =
    { $index ->
       *[other] 項目 { $index }（{ $name }）の範囲が逆です（{ $value }）。
    }
manage-cron-range =
    { $index ->
       *[other] 項目 { $index }（{ $name }）は { $range } の範囲で指定してください。現在値 { $value }。
    }
ui-manage-failed-action = 操作に失敗しました — { $action }
ui-manage-user-cron = 現在のユーザー { $user } の crontab
ui-manage-root-cron = root の crontab
ui-manage-last-change = Rokan による最終変更 { $time }
ui-manage-tomorrow = 明日
ui-manage-journal-loaded =
    { $count ->
       *[other] 最新 { $count } 行を表示中 · 上にスクロールして過去のログを表示
    }
ui-manage-file-loaded = 末尾 { $size } を読み込み済み · 上にスクロールして前の内容を表示
ui-manage-edit = 定期タスクを編集
ui-manage-pause = 一時停止
ui-manage-resume = 再開
ui-manage-delete = 定期タスクを削除
manage-every-minutes =
    { $n ->
       *[other] { $n }分ごと
    }
manage-every-hours =
    { $n ->
       *[other] { $n }時間ごとの{ $minute }分
    }
manage-daily = 毎日 { $time }
manage-weekly = { $days } { $time }
manage-monthly =
    { $day ->
       *[other] 毎月 { $day } 日 { $time }
    }
manage-yearly = 毎年1月1日 00:00
manage-reboot = 起動時
manage-day-range = { $start }～{ $end }
list-separator = 、
manage-sun = 日
manage-mon = 月
manage-tue = 火
manage-wed = 水
manage-thu = 木
manage-fri = 金
manage-sat = 土
ui-manage-frequency = 頻度
ui-manage-minutes = 分単位
ui-manage-hours = 時間単位
ui-manage-every = 間隔
ui-manage-unit-minutes = 分
ui-manage-unit-hours = 時間
ui-manage-daily = 毎日
ui-manage-weekly = 毎週
ui-manage-monthly = 毎月
ui-manage-yearly = 毎年（1月1日 00:00）
ui-manage-custom-frequency = カスタム
ui-manage-minute = 分
ui-manage-day = 日付
ui-manage-time = 時刻
ui-manage-weekdays = 曜日
ui-manage-expression = スケジュール式
ui-manage-expression-hint = 分 時 日 月 曜日、または @reboot, @hourly, @daily, @weekly, @monthly, @yearly
ui-manage-expression-error = スケジュール式が無効です
ui-manage-command = コマンド
ui-manage-user = ユーザー
ui-manage-current-user = 現在のユーザー
ui-manage-next = 次回実行
ui-manage-next-three = 今後3回の実行
ui-manage-timers = systemd タイマー
ui-manage-last-result = 前回の結果
ui-manage-related-service = 関連サービス
ui-manage-schedule = スケジュール
ui-manage-source = 読み込み元
ui-manage-comment = コメント
ui-manage-comment-hint = 直前の行に # で始めて記載
ui-manage-save-note = 保存前に現在の crontab を自動バックアップ
ui-manage-backups = バックアップとロールバック
ui-manage-backup-time = バックアップ日時
ui-manage-changes = 行数の変化
ui-manage-backup-note = 直近5件のバックアップを保持します。保存前とロールバック前に毎回現在の内容をバックアップします。
ui-manage-journal = ジャーナル
ui-manage-log-files = ログファイル
ui-manage-all-services = 全サービス
ui-manage-all-levels = 全レベル
ui-manage-quarter-hour = 15分
ui-manage-hour = 1時間
ui-manage-today = 今日
ui-manage-custom = カスタム…
ui-manage-keyword = キーワードで絞り込む
ui-manage-follow = 最新ログを追跡
ui-manage-earlier = 以前の項目を読み込む
ui-manage-filter-file = ファイル名で絞り込む
ui-manage-size = サイズ
ui-manage-modified = 変更日時
ui-manage-compressed = 圧縮済み
ui-manage-no-read = 読み取り権限なし
ui-manage-compressed-hint = 圧縮されたローテーション済みファイルは一覧に表示されますが、まだ開けません。
manage-connect-note = サービス、定期タスク、ログの管理には接続が必要です。
ui-manage-journal-empty = この期間とレベルに該当するログはありません
manage-unsupported-note = この接続ではエージェントを利用できません。SSH 転送が無効か、システムが未対応の可能性があります。
ui-manage-restart-title = 「{ $unit }」を再起動しますか？
ui-manage-disable-title = 「{ $unit }」の自動起動を無効にしますか？
ui-manage-stop-note = 再度起動するまでサービスは利用できません。起動設定は変わりません。
ui-manage-nginx-note = nginx を再起動するまでサイトとリバースプロキシは利用できません。起動設定は変わりません。
ui-manage-restart-note = 再起動すると既存の接続が一時中断する場合があります。
ui-manage-disable-note = 起動時にサービスを自動で開始しなくなります。現在の状態は変わりません。
ui-manage-restart-service = サービスを再起動
ui-manage-disable-service = 自動起動を無効化
ui-manage-delete-title = この定期タスクを削除しますか？
ui-manage-rollback-title = { $time } のバックアップに戻しますか？
ui-manage-restore = ロールバック
ui-manage-truncated = 一部の結果のみ表示
ui-manage-file-gap = ログの変更または欠落があり、末尾から再読み込みしました。
ui-manage-gap = ログの一部が欠落しています。更新して再読み込みしてください。
ui-manage-since = 開始
ui-manage-until = 終了
ui-manage-previous = 前の一致
ui-manage-next-match = 次の一致
ui-manage-load-error = 読み取り不可
ui-manage-no-backups = バックアップなし
ui-manage-end-follow = 追跡を停止
ui-manage-search-file = ファイル内を検索

bench-title = ベンチマーク
bench-local = この Mac
    .windows = この PC
    .linux = このコンピューター
bench-host = ホスト
bench-single = CPU シングルコア
bench-multi = CPU マルチコア
bench-memory = メモリ帯域幅
bench-disk = ディスク
bench-write = シーケンシャル書き込み
bench-read = シーケンシャル読み取り
bench-random = 4 KiB ランダム読み取り
bench-net-down = ダウンロード
bench-net-up = アップロード
bench-latency = 遅延
bench-latency-timeout = タイムアウト
bench-net-dns = 失敗 · DNS 解決エラー
bench-net-connect = 失敗 · 接続不可
bench-net-tls = 失敗 · TLS ハンドシェイクエラー
bench-net-http = 失敗 · HTTP 応答が無効
bench-net-timeout = 失敗 · タイムアウト
bench-net-unsupported = 失敗 · ネットワークテスト不可
bench-region-cf = 最寄りの Cloudflare
bench-region-us-west = 米国西部
bench-region-us-east = 米国東部
bench-region-eu = フランクフルト
bench-region-tokyo = 東京
bench-region-singapore = シンガポール
bench-region-hongkong = 香港
bench-region-hangzhou = 杭州
bench-region-beijing = 北京
bench-region-shenzhen = 深圳
bench-skip-file-limit = 一時ファイルがプロセスのファイルサイズ上限を超えるためスキップ
bench-skip-space-short = スキップ · 空き不足
bench-skip-memory-short = スキップ · RAM ディスク
bench-skip-overlay-short = スキップ · オーバーレイ
bench-skip-network-short = 除外・ネット
bench-skip-unwritable-short = スキップ · 書き込み不可
bench-skip-file-limit-short = スキップ · ファイル上限
bench-skip-space = 空き容量不足のためスキップ
bench-skip-memory = メモリ上のディスクのためスキップ
bench-skip-overlay = オーバーレイファイルシステム上のためスキップ
bench-skip-network = ネットワークまたは FUSE ボリューム上のためスキップ
bench-skip-unwritable = 書き込み不可のディレクトリのためスキップ
bench-busy = このホストではベンチマークを実行中です。
bench-failed = ベンチマークを完了できませんでした。
bench-save-failed = ベンチマーク結果を保存できませんでした。
bench-cpu-parts =
    { $integer ->
       *[other] 整数 { $integer } · Deflate { $deflate } · SHA-256 { $sha } · 行列 { $matrix }
    }
bench-logical =
    { $count ->
       *[other] 論理コア { $count }
    }
ui-bench-open = ベンチマーク…
ui-bench-compare = 比較…
ui-bench-runs =
    { $count ->
       *[other] { $count }
    }
ui-bench-running = ベンチマーク中
ui-bench-unsupported = この OS ではベンチマークを利用できません
ui-bench-install = ベンチマークにはエージェントをインストールしてください
ui-bench-offline = 接続してベンチマークを実行
ui-bench-old = 旧版
ui-bench-single =
    { $score ->
       *[other] 単 { $score }
    }
ui-bench-multi =
    { $score ->
       *[other] 全 { $score }
    }
ui-bench-title = { $name } のベンチマーク
ui-bench-warning = 約20秒間 CPU とディスクの使用率が最大になり、サービスが遅くなる場合があります。ディスクテストでは 256 MB の一時ファイルを書き込み、終了後に削除します。
ui-bench-items = テスト項目
ui-bench-warning-net = 約35秒間 CPU とディスクの使用率が最大になり、サービスが遅くなる場合があります。ディスクテストでは 256 MB の一時ファイルを書き込み、終了後に削除します。ネットワークテストでは Cloudflare の速度測定サービスと複数の地域のテストサーバーに接続します。
ui-bench-latency = 遅延（TCP 接続3回の中央値）
ui-bench-latency-region = 遅延 · { $region }
ui-bench-latency-cf = 遅延 · Cloudflare
ui-bench-dir = ディスクテスト用ディレクトリ
ui-bench-dir-note = テストするディスクのディレクトリを選択
ui-bench-free = 空き { $size }
ui-bench-start = ベンチマーク開始
ui-bench-stop = ベンチマークをキャンセル
ui-bench-wait = 待機中
ui-bench-complete = 完了
ui-bench-progress =
    { $seconds ->
       *[other] 残り約 { $seconds }秒 · 監視は継続し、このホストのアラートを一時停止中
    }
ui-bench-result = ベンチマーク結果 · { $name }
ui-bench-version = スコアバージョン { $version }
ui-bench-item = 項目
ui-bench-current = 今回
ui-bench-previous = 前回
ui-bench-change = 変化
ui-bench-ratio = マルチコア倍率
ui-bench-excluded = { $date } の結果はスコアバージョンが異なるため除外しました。
ui-bench-copy = テキストとしてコピー
ui-bench-comparison = ベンチマーク比較
ui-bench-hosts =
    { $count ->
       *[other] ホスト { $count } 台
    }
ui-bench-mismatch = 旧スコアバージョン
ui-bench-empty = 結果なし
ui-bench-latest = スコアバージョン { $version } の最新結果のみ比較します。
ui-bench-rerun = 比較するにはスコアバージョンが異なるホストで再度実行してください。

manage-cert-renew = 更新
manage-cert-test = 更新テスト
manage-cert-force = 強制更新
manage-cert-renewed = 証明書を更新しました。
manage-cert-renewed-days =
    { $days ->
       *[other] 証明書を更新しました。新しい証明書は { $days } 日後に期限切れになります。
    }
manage-cert-not-due = まだ証明書の更新時期ではありません。
manage-cert-passed = 更新テストに成功しました。
manage-cert-exit =
    { $code ->
       *[other] 更新に失敗しました（終了コード { $code }）。
    }
manage-cert-failed = 更新に失敗しました。
manage-cert-timeout =
    更新は10分でタイムアウトし停止しました。
    証明書にフックが設定されている場合は、対象サービスの再開を確認してください。
manage-cert-reloaded = nginx を再読み込みしました。サイトは新しい証明書を使用中です。
manage-cert-not-running = nginx は停止中です。次回起動時に新しい証明書を使用します。
manage-cert-reload-failed = nginx の再読み込みに失敗しました（{ $reason }）。サイトは古い証明書を使用中です。設定を確認し、「サービス」で nginx を再読み込みしてください。
cert-alert-soon =
    { $days ->
       *[other] { $domain } の証明書は { $days } 日後に期限切れになります。
    }
cert-alert-expired = { $domain } の証明書は期限切れです。
ui-cert-hooks-note = 更新時に証明書のフックを実行するため、サイトが一時中断する場合があります。
ui-cert-standalone-note = スタンドアロン検証には空きポートが必要です。更新中はサイトが一時中断する場合があります。
ui-cert-unmanaged = certbot 管理外の証明書はここで更新できません。
ui-cert-missing = ホストに certbot 実行ファイルがないため更新できません。
ui-cert-notice = 証明書の期限アラート

ui-fw = ファイアウォール
ui-fw-action = 動作
ui-fw-listener = 待受
ui-fw-any = すべて
ui-fw-current = 現在の接続
ui-fw-raw = 原文
ui-fw-zone = 既定ゾーン { $zone }
ui-fw-policy = 既定値 · 受信 { $incoming } · 送信 { $outgoing }
ui-fw-order = 上から順に最初に一致したルールを適用します。
ui-fw-docker = Docker が公開したポートにはこの制限は適用されません。
ui-fw-cloud = クラウドのセキュリティグループと上流ルーターのルールは表示されません。
ui-fw-missing-detail = Rokan はこれらのファイアウォールを介してポートを管理し、nftables や iptables を直接変更しません。インストール後も無効のままです。
ui-fw-zones =
    { $count ->
       *[other] ほかの有効なゾーン（{ $count } 件）— { $zones }。ここでは既定ゾーンのみ管理します。
    }
ui-fw-masquerade = マスカレードは有効ですが、ここでは管理できません。
ui-fw-sources = このゾーンの送信元の割り当てはここでは管理できません。
ui-fw-interfaces = このゾーンのネットワークインターフェイスの割り当てはここでは管理できません。
ui-fw-differs = 一時ルールにより実行時設定と永続設定が異なります。
ui-fw-differs-detail = 実行時ルールを表示しています。変更は両方の設定に適用されます。
ui-fw-builtins = このホストの組み込みチェーンは ufw が管理します。
ui-fw-builtins-detail = 変更を元に戻すかファイアウォールの有効・無効を切り替えると、他のプログラムが追加したルールは消去されます。
ui-fw-stopped = firewalld は停止中です。ルールは無効です。
ui-fw-stopped-detail = firewalld の停止中はルールを読み取れません。
ui-fw-off = 無効です。以下のルールは適用されていません。
ui-fw-verifying = 接続を検証中…
ui-fw-verifying-detail = { $change }。検証中は他の変更ができません。
ui-fw-change = { $action }「{ $rule }」
ui-fw-reverted = 未適用 — { $change }。
ui-fw-auto = 前回の変更は60秒以内に確認されなかったため、自動で元に戻りました。
ui-fw-unconfirmed = 前回の変更は確認前に元に戻りました。
ui-fw-others = その間の他の変更も元に戻りました。
ui-fw-unrestored = 前回のファイアウォール変更は元に戻っていません。
ui-fw-failed-detail = 現在のルールが新規接続を遮断する可能性があります。接続を維持したまま、ターミナルまたはホストコンソールでルールを確認してください。
ui-fw-enable = 有効にする…
ui-fw-disable = 無効にする…
ui-fw-edit = 編集…
ui-fw-delete = 削除…
ui-fw-add = 追加
ui-fw-port-empty = 空欄は全ポート
ui-fw-port-hint = 単一、範囲（8000:8010）、一覧（80,443）
ui-fw-port-error = 1～65535 のポートを15個まで指定してください。
ui-fw-range-error = 開始ポートは終了ポートより小さくしてください。
ui-fw-source = 送信元
ui-fw-source-empty = 空欄は全送信元
ui-fw-source-hint = アドレスまたはネットワーク（203.0.113.45 や 10.0.0.0/8 など）。空欄は全送信元。
ui-fw-source-error = アドレスまたはネットワークが無効です。
ui-fw-position = 位置
ui-fw-first = 先頭
ui-fw-last = 末尾
ui-fw-position-hint = 最初に一致したルールを適用します。既定では拒否、応答して拒否、制限のルールが先頭です。
ui-fw-edit-hint = 編集したルールはこの位置に移動します。
ui-fw-optional = 任意
ui-fw-comment-error = コメントはハイフンで始められず、引用符とバックスラッシュは使えません。
ui-fw-comment-length = コメントは制御文字を除く80文字以内です。
ui-fw-verify-hint = 適用後に SSH 接続を確認し、失敗時は変更を元に戻します。
ui-fw-delete-title = このルールを削除しますか？
ui-fw-any-source = すべての送信元
ui-fw-summary = { $rule }。
ui-fw-delete-allow = { $rule }。削除するとこれらの送信元からポートにアクセスできなくなります。
ui-fw-delete-other = { $rule }。このルールによるアクセス制限はなくなります。
ui-fw-edit-title = 変更を保存しますか？
ui-fw-force-delete = このまま削除
ui-fw-force-edit = このまま編集
ui-fw-disable-title = { $host } のファイアウォールを無効にしますか？
ui-fw-disable-detail = ポートへの制限は解除されます。ルールは保持され、いつでも再度有効にできます。
ui-fw-firewalld-disable-detail = firewalld を無効にするとポートへの制限が解除されます。永続設定は残り、実行時のみのルールは失われます。
ui-fw-enable-title = { $host } のファイアウォールを有効にしますか？
ui-fw-enable-detail =
    { $count ->
       *[other] 外部からは許可したポートにのみアクセスできます。現在のルールは { $count } 件です。
    }
ui-fw-enable-missing =
    { $port ->
       *[other] 外部からは許可したポートにのみアクセスできます。現在 SSH ポート { $port } を許可するルールがありません。
    }
ui-fw-enable-unknown = 外部からは許可したポートにのみアクセスできます。現在の SSH ポートが不明です。許可ルールを確認してください。接続失敗時は自動で元に戻ります。
ui-fw-enable-firewalld = firewalld の永続設定で接続を制限します。現在の SSH ポートが遮断されると60秒以内に自動で元に戻ります。
ui-fw-allow-ssh =
    { $port ->
       *[other] SSH ポート { $port }（TCP）も許可
    }
ui-certs = 証明書
ui-cert-notice-hint = ホスト接続中に毎日証明書の期限を確認し、期限が近づくと通知します。
ui-cert-daily = 毎日期限を確認
ui-cert-attention = 要対応
ui-cert-search = ドメインを検索
ui-cert-nginx = nginx 設定 /etc/nginx/nginx.conf
ui-cert-domains = ドメイン
ui-cert-expiry = 有効期限
ui-cert-issuer = 発行者
ui-cert-both = 両方
ui-cert-days =
    { $days ->
       *[other] { $days } 日
    }
ui-cert-left =
    { $days ->
       *[other] { $days } 日後に期限切れ
    }
ui-cert-expired = 期限切れ
ui-cert-overdue =
    { $days ->
       *[other] { $days } 日前に期限切れ
    }
ui-cert-soon = 期限間近
ui-cert-urgent = 緊急
ui-cert-future = 有効期間前
ui-cert-valid = 有効期間
ui-cert-auto = 自動更新
ui-cert-no-job = 定期タスクが見つかりません
ui-cert-impossible = 利用不可 · 認証フックなしの手動検証
ui-cert-serial = シリアル番号
ui-cert-fingerprint = SHA-256 指紋
ui-cert-sites = この証明書を使用するサイト
ui-cert-global = グローバル
ui-cert-sites-note = nginx 設定から取得
ui-cert-unreadable = 読み取り不可
ui-cert-upload-time = アップロード日時
ui-cert-file = 証明書
ui-cert-auth = 検証方法
ui-cert-plugin = nginx プラグイン
ui-cert-hooks = フック
ui-cert-no-test = 別の認証局（{ $issuer }）の証明書です。更新テストは利用できません。
ui-cert-empty = 証明書が見つかりません
ui-cert-empty-detail = certbot ディレクトリ（/etc/letsencrypt）と nginx 設定で参照される証明書を確認しました。
ui-cert-nginx-error = nginx 設定を読み取れず、参照先の証明書は表示されません。
ui-cert-line =
    { $line ->
       *[other] { $file }、{ $line } 行目 — { $reason }
    }
manage-cert-syntax = 設定の構文が無効です
manage-cert-many = 設定ファイルが多すぎます
manage-cert-deep = 設定の入れ子が深すぎます
manage-cert-large = ファイルが大きすぎます
ui-cert-regular = 通常ファイルではありません
ui-cert-invalid = 証明書ファイルではありません
manage-cert-unreadable = ファイルを読み取れません
ui-cert-trouble = 読み取り不可 — { $reason }
ui-cert-renewing = 更新中…
ui-cert-running = ページを離れたり切断したりしてもホスト上で更新が続きます。
ui-cert-refresh-failed = 証明書を再読み込みできません — { $reason }。
ui-cert-interrupted = 更新が中断されました。結果は不明です。
ui-cert-reattach = 更新処理に再接続
ui-cert-force = 強制更新…
ui-cert-truncated = 以前の出力は省略しました。最新の出力のみ表示します。
ui-cert-force-title = 「{ $name }」を強制更新しますか？
ui-cert-force-detail =
    { $days ->
       *[other] この証明書は { $days } 日後に期限切れになります。認証局は同じドメイン群への申請数を制限します。強制更新を繰り返すと一時的に拒否される場合があります。
    }

manage-site-name = 英小文字、数字、ドット、ハイフンで1～63文字。先頭は英小文字または数字です。
manage-site-name-taken = サイト名または設定ファイル名が使用中です。
manage-site-domains = ドメインを1つ以上入力してください。
manage-site-domain = 「{ $value }」は無効なドメインです。
manage-site-domain-taken =
    { $port ->
       *[other] { $domain }:{ $port } は { $site } が使用中です。
    }
manage-site-listen = HTTP または HTTPS を有効にしてください。両方使う場合は別々のポートを指定してください。
manage-site-port = 1～65535 のポートを入力してください。
manage-site-port-busy =
    { $port ->
       *[other] { $process } がポート { $port } で待ち受けています。nginx は使用できません。
    }
manage-site-proxies = このサイト種別の転送ルールを確認してください。
manage-site-path = 「{ $value }」は無効なパスです。/ で始めてください。
manage-site-path-repeated = パス「{ $value }」が重複しています。
manage-site-target = http:// または https:// で始まる有効な宛先を入力してください。
manage-site-root = 保護ディレクトリ外の絶対パスを入力してください。
manage-site-root-missing = サイトディレクトリがありません。
manage-site-index = スラッシュを含まないファイル名を1つ以上入力してください。
manage-site-redirect = このサイト種別のリダイレクト設定を確認してください。
manage-site-user = ユーザー名「{ $value }」が無効か使用中です。
manage-site-user-password = { $value } のパスワードを入力してください。
manage-site-no-worker = nginx ワーカーのグループが不明なため、パスワード保護を有効にできません。
manage-site-limit = レートは1～10000、バーストは0～10000で入力してください。
manage-site-custom = カスタム設定は 16 KiB 以内です。
manage-site-cert = 証明書または秘密鍵がありません。別の証明書を選択してください。
manage-site-no-directory = メイン設定に conf.d または sites-enabled が含まれず、サイトを作成できません。
manage-site-too-many = ドメインは100件、転送ルール、リダイレクト、ユーザーは各50件までです。
manage-site-rejected = 設定の検証に失敗し、変更を元に戻しました。
manage-site-broken = 既存の nginx 設定が検証に失敗しました。修正するまでフォームで変更できません。
manage-site-reload-failed = nginx の再読み込みに失敗し、変更を元に戻しました。
manage-site-restore-failed = nginx 設定を復元できません。ファイルを確認し、再試行してください。
manage-site-invalid = サイト設定を確認してください。
manage-cert-invalid = 証明書を保存できませんでした。
manage-cert-chain = 証明書チェーンを解析できません。PEM 形式か確認してください。
manage-cert-order = 証明書チェーンの順序が不正です。各証明書の直後に発行者の証明書を置いてください。
manage-cert-expired = 証明書は期限切れです。
manage-cert-not-yet-valid = 証明書の有効期間がまだ始まっていません。
manage-cert-key = 秘密鍵を解析できません。
manage-cert-key-encrypted = 先に秘密鍵のパスフレーズを解除してください。
manage-cert-key-kind = 未対応の秘密鍵です。RSA または ECDSA（P-256、P-384）を使用してください。
manage-cert-mismatch = 秘密鍵が証明書と一致しません。
manage-cert-uncovered = 新しい証明書は { $domains } を対象に含みません。ブラウザに証明書エラーが表示されます。
manage-cert-in-use = 次のサイトがこの証明書を使用中です。先に証明書を変更するか HTTPS を無効にしてください。{ $sites }
manage-cert-incomplete = nginx 設定をすべて読み取れないため、証明書が未使用とは断定できません。
manage-cert-delete-blocked = 証明書を削除できません。
manage-cert-too-large = ファイルが 64 KiB を超えるため、証明書や秘密鍵に使えません。
manage-site-proxy = プロキシ
manage-site-static = 静的
manage-site-redirect-type = リダイレクト
manage-site-manual = 手書き
manage-site-enabled = 有効
manage-site-disabled = 無効
manage-site-edited = 変更済み
manage-site-missing = 設定削除済み
manage-site-unloaded = 未読み込み
manage-site-applied = 適用しました。
manage-site-not-running = nginx は停止中です。変更は次回起動時に反映されます。
manage-site-saved-invalid = 保存しましたが、設定の検証にはまだ失敗しています。
manage-site-restored = 前回の変更は中断されたため自動で元に戻りました。
manage-site-stopped = nginx が停止中のためサイトを利用できません。
manage-site-selinux = SELinux が nginx からバックエンドへの接続を遮断しています。リバースプロキシは 502 を返します。
manage-site-incomplete =
    { $line ->
       *[other] nginx 設定をすべて読み取れません。{ $file } の { $line } 行目 — { $reason }。
    }
manage-site-other-config = このホストは { $path } を使用中です。Rokan は systemd 配下で /etc/nginx/nginx.conf を使用する nginx のみ管理できます。
manage-site-no-binary = nginx 実行ファイルがありません。サイトは読み取り専用です。
manage-site-unknown = nginx.service の状態不明。サイトは読み取り専用です。
manage-site-create = サイトを作成
manage-stats-settings-save = サイト統計設定を保存
manage-site-save = サイトを編集
manage-site-enable = サイトを有効化
manage-site-disable = サイトを無効化
manage-site-delete = サイトを削除
manage-site-version = サイトのバージョンを復元
manage-site-overwrite = 設定を上書き
manage-site-detach = 手書きサイトに変換
manage-site-file-write = 設定を編集
manage-site-restore = 設定の復元を再試行
manage-cert-upload = 証明書をアップロード
manage-cert-replace = 証明書を置換
manage-cert-delete = 証明書を削除
manage-nginx-install = nginx をインストール
manage-selinux-allow = nginx からバックエンドへの接続を許可

agent-uninstall-sites =
    { $sites ->
       *[other] Rokan のサイト（{ $sites } 件）と証明書（{ $certs } 件）はこのホストで引き続き機能します。再管理するにはエージェントを再インストールしてください。
    }
agent-uninstall-retained = Rokan のサイトと証明書はこのホストで引き続き機能します。再管理するにはエージェントを再インストールしてください。
ui-sites = サイト
ui-site-tab-sites = サイト
ui-site-tab-stats = 統計
ui-stats-today = 今日
ui-stats-yesterday = 昨日
ui-stats-last7 = 過去7日間
ui-stats-last30 = 過去30日間
ui-stats-all-sites = 全サイト
ui-stats-pv = ページビュー
ui-stats-uv = 訪問者
ui-stats-ips = IP
ui-stats-bytes = 通信量
ui-stats-requests = リクエスト数
ui-stats-error-rate = エラー率
ui-stats-paths = 人気のパス
ui-stats-referrers = 参照元
ui-stats-visitor-ips = 訪問者の IP
ui-stats-countries = 地域
ui-stats-country-unknown = 不明
ui-stats-geo-credit = IP 位置情報提供 DB-IP
ui-stats-geo-pending = IP データベースが未取得のため、地域は一時的に「不明」と表示されます。
ui-stats-geo-failed = IP データベースの取得に失敗しました。明日エージェントが再試行します。
ui-stats-clients = クライアントとクローラー
ui-stats-statuses = ステータスコード
ui-stats-errors = エラーリクエスト
ui-stats-slow = 低速リクエスト
ui-stats-direct = 直接アクセス
ui-stats-other = その他
ui-stats-settings = 統計設定…
ui-stats-retention = 保持日数
ui-stats-view = 統計を表示
ui-site-stats-toggle = アクセス統計
ui-site-stats-toggle-note = オフにすると訪問の記録を停止します。既存データは期限まで保持されます。
ui-stats-empty = 指定期間の訪問はありません。
ui-stats-disabled = このサイトのアクセス統計はオフです。
ui-stats-manual = Rokan 以外で作成したサイトは統計対象外です。
ui-stats-dropped =
    { $count ->
       *[other] 長すぎるアクセス記録 { $count } 件を除外しました。
    }
ui-stats-unavailable = 統計を利用できません
ui-stats-host = ホスト時刻
ui-stats-hourly = 時間別
ui-stats-daily = 日別
ui-stats-dates = { $from }～{ $to }
ui-stats-recent = 最新200件（サイトごとに500件保持）
ui-stats-retention-note = 1～365 日で指定してください。古い統計は毎日削除されます。
ui-stats-empty-note = 有効化した時点から訪問を集計し、エージェントが毎分保存します。
ui-stats-disabled-note = 記録停止前のデータを表示しています。
ui-stats-manual-note = Rokan で作成・管理するサイトのみ集計します。
ui-stats-no-sites = このホストに Rokan のサイトはありません
ui-stats-no-sites-note = 新規サイトのアクセス統計は既定で有効です。
ui-stats-client = クライアント
ui-stats-spider = クローラー
ui-stats-share = 割合
ui-stats-count = 回数
ui-stats-average = 平均
ui-stats-method = メソッド
ui-stats-no-rows = 記録なし
ui-stats-duration =
    { $time ->
       *[other] { $time } ms
    }

ui-site-default = 既定サイト（_）
ui-site-directory = サイトディレクトリ { $path }
ui-site-stopped = 停止中
ui-site-main = メイン設定（nginx.conf）を編集…
ui-site-main-short = メイン設定を編集…
ui-site-service = 「サービス」で nginx を表示
ui-site-type = 種類
ui-site-target = 転送先 URL
ui-site-target-column = 転送先
ui-site-listen = 待受
ui-site-config = 設定ファイル
ui-site-log = アクセスログ
ui-site-log-unlisted = このアクセスログはホストの一覧にありません。
ui-site-modified = 最終変更
ui-site-line =
    { $line ->
       *[other] { $line } 行目
    }
ui-site-others = このファイルの他のサイト
ui-site-manual-note = Rokan 以外で作成された手書きサイトです。設定をテキストで編集してください。
ui-site-forward = プロキシ転送
ui-site-forward-target = 転送先
ui-site-cert-path = 証明書ファイル
ui-site-on = 有効
ui-site-off = 無効
ui-site-disable = 無効にする…
ui-site-enable = 有効にする
manage-site-restore-files =
    { $count ->
       *[other] nginx 設定を復元できません。未復元ファイル { $count } 件。
    }
ui-site-read-note = 一覧は不完全な可能性があります。読み取れた設定のみドメインの競合を確認します。
ui-site-check-files = ファイルを確認し、再試行してください。
ui-site-applied = { $name } の変更が反映されました。nginx を再読み込みしました。
ui-site-logs-help = 「ログ」で nginx のエラーログを確認してください。
ui-site-timeout = nginx の再読み込みまたはポート { $ports } の待受開始がタイムアウトし、変更を元に戻しました。
ui-site-used = ドメイン使用中
ui-site-busy = ポート使用中
ui-site-worker = メイン設定に user ディレクティブがありません
ui-site-preserved = 編集内容は保持されています。
ui-site-view-history = 表示…
ui-site-version-create = 作成
ui-site-version-edit = 編集
ui-site-version-enable = 有効化
ui-site-version-disable = 無効化
ui-site-version-restore = 復元
ui-site-version-overwrite = 上書き
ui-site-port-name =
    { $port ->
       *[other] { $name }（ポート { $port }）
    }
ui-site-expires =
    { $days ->
       *[other] { $days } 日後
    }
ui-site-history = バージョン履歴
ui-site-history-note = 最新5版を保持します。復元時はその版から設定を再生成し、アクセスパスワードは変更しません。
ui-site-current = 現在
ui-site-restore-this = このバージョンを復元…
ui-site-restore-title = { $time } のバージョンを復元しますか？
ui-site-restore-detail = 設定を再生成し nginx を再読み込みします。現在の設定は履歴に残り、アクセスパスワードは変わりません。
ui-site-restore = 復元
ui-site-edit-config = 設定を編集
ui-site-impact =
    { $count ->
       *[other] 保存するとこのファイル内の全 { $count } サイトに影響します。{ $sites }。
    }
ui-site-file-restore = 現在のファイルをバックアップします。復元時に設定を検証し nginx を再読み込みします。
ui-site-file-invalid = { $path } を編集できません。256 KiB 以下の UTF-8 テキストが必要です。
ui-site-conflict = 設定が別の場所で変更されました。ローカルの下書きは残っています。再読み込みするとローカルの変更を破棄します。
ui-site-disable-title = サイト { $name } を無効にしますか？
ui-site-disable-detail = 設定ファイルを削除し nginx を再読み込みします。再開用に設定は保持します。これらのドメインへの要求には既定サイトが応答します。
ui-site-delete-title = サイト { $name } を削除しますか？
ui-site-delete-detail = 設定ファイル、設定、履歴を削除し nginx を再読み込みします。取り消せません。
ui-site-delete-root = サイトディレクトリ { $path } も削除
ui-site-edited-title = { $name } の設定が手動で変更されました
ui-site-edited-detail = { $file } は Rokan が最後に生成した設定と異なります。フォームの設定で上書きするか、手書きに変換してテキストで編集してください。
ui-site-missing-title = { $name } の設定が削除されました
ui-site-missing-detail = サイト設定は残っています。設定を再生成し nginx を再読み込みして復元してください。
ui-site-regenerate = 再生成
ui-site-save = 保存して適用
ui-site-save-note = 設定を検証し nginx を再読み込みします。失敗時は元に戻します。
ui-site-name-hint = 設定ファイルは rokan-{ $name }.conf です。作成後に名前は変更できません。
ui-site-locked = 作成後は変更できません
ui-site-domains-hint = 1行に1つ。*.example.com などのワイルドカードに対応します。
ui-site-http = HTTP ポート
ui-site-http-hint = 空欄で HTTP を無効化
ui-site-https = HTTPS を有効化
ui-site-https-port = HTTPS ポート
ui-site-redirect-https = HTTP を HTTPS にリダイレクト
ui-site-hsts = HSTS によりブラウザは1年間これらのドメインで HTTPS を使用します。後で HSTS や HTTPS を無効にしても、既訪問者には適用され続けます。
ui-site-select-cert = 証明書を選択
ui-site-uncovered = 証明書の対象外のドメインです
ui-site-bind = このまま関連付ける
ui-site-proxy-example = 例：{ $source } を { $target } に転送します。転送先のパスが一致した接頭辞を置換します。
ui-site-remove-proxy =
    { $row ->
       *[other] 転送を削除（{ $row } 行目）
    }
ui-site-root = サイトディレクトリ
ui-site-root-hint = 既定のディレクトリがない場合は { $user } を所有者として仮のトップページとともに作成します。ほかのディレクトリは事前に作成してください。
ui-site-index = インデックスファイル
ui-site-index-hint = ファイル名は空白で区切る
ui-site-method = 方式
ui-site-permanent = 恒久（301）
ui-site-temporary = 一時（302）
ui-site-keep = パスとクエリを維持
ui-site-redirect-example = 例：{ $source } から { $target } にリダイレクトします。
ui-site-rules = リダイレクトルール
ui-site-remove-rule =
    { $row ->
       *[other] ルールを削除（{ $row } 行目）
    }
ui-site-access = アクセス制御
ui-site-password = アクセスパスワード
ui-site-add-user = ユーザーを追加
ui-site-remove-user =
    { $row ->
       *[other] ユーザーを削除（{ $row } 行目）
    }
ui-site-password-note = サイト全体に適用します。保存済みパスワードは表示できません。空欄で現在のパスワードを維持します。
ui-site-plain = HTTPS が無効です。パスワードが平文で送信されます。
ui-site-unchanged = 変更なし
ui-site-limit = レート制限
ui-site-rate = IP ごとの毎秒リクエスト数
ui-site-burst = バースト
ui-site-burst-note = 一時的に許可する追加リクエスト数
ui-site-custom = カスタム設定
ui-site-custom-note = server ブロックの末尾にそのまま挿入します。最大 16 KiB。
ui-site-absent = このホストに nginx がありません
ui-site-package = nginx.org の公式リポジトリを追加し、安定版 nginx をインストールして自動起動を有効にします。
ui-site-no-package = このホストには apt、dnf、pacman がありません。手動でインストールして更新してください。
ui-site-installing = nginx をインストール中…
ui-site-install-note = ページを離れたり切断したりしてもホスト上でインストールが続きます。
ui-site-slow = 10分経過後もインストール中です…
ui-site-slow-note = パッケージマネージャーが他のインストールの終了を待っている可能性があります。
ui-site-installed = nginx をインストールして起動しました。
ui-site-install-failed = nginx のインストールに失敗しました。
ui-site-start-failed = nginx をインストールしましたが起動できませんでした。
ui-site-enable-failed = nginx をインストールしましたが自動起動を有効にできませんでした。
ui-site-exit =
    { $code ->
       *[other] 終了コード { $code }
    }
ui-site-logs-note = 詳細は「ログ」を確認してください。
ui-site-read-only = サイトは読み取り専用です。
ui-site-include = サイトを作成するにはメイン設定の http ブロックに include /etc/nginx/conf.d/*.conf; を追加してください。
ui-site-repair = 「設定を編集」で問題を修正して再試行してください。
ui-site-output = 出力を表示
ui-site-copy = 出力をコピー
ui-site-stopped-note = 変更は保存され、次回起動時に反映されます。
ui-site-not-reloaded = nginx は再読み込みされていません。
ui-site-closed = ファイアウォールがポート { $ports } を遮断しています。外部から { $name } にアクセスできません。
ui-site-open = 許可
ui-site-allow = 許可
ui-site-selinux-note = 許可すると httpd_can_network_connect が有効になります。
ui-site-not-included =
    { $count ->
       *[other] メイン設定から { $path } が外れ、そこにある Rokan の { $count } サイトが読み込まれていません。
    }
ui-cert-not-due-detail =
    { $days ->
       *[other] certbot は期限まで30日以内に更新します。この証明書は残り { $days } 日です。
    }
ui-cert-passed-detail = 認証局のステージング環境でテストしました。証明書は変更されず、自動更新を続行できます。
ui-cert-chain-order =
    { $next ->
       *[other] 証明書 { $next } は証明書 { $previous } の発行者ではありません。
    }
ui-cert-expired-on = 証明書は { $date } に失効しました。
ui-cert-valid-from = 証明書は { $date } から有効です。
ui-cert-uncovered = 新しい証明書に含まれないドメイン
ui-cert-uncovered-note = { $domains }。この証明書を使用中のサイトは { $sites } です。ブラウザに証明書エラーが表示されます。
ui-cert-replace-failed = 設定の検証に失敗しました。元の証明書を使用中です。
ui-issue-done-days =
    { $days ->
       *[other] 証明書を発行しました。{ $days } 日後に期限切れになります。
    }
ui-issue-cloud-saved = ホスト接続中にこのデバイスが更新します。サイトの HTTPS 設定で証明書を選択してください。
ui-issue-config = 設定の検証に失敗しました。
ui-issue-no-order = 検証パスの確認に失敗しました。注文は行われず、上限にも加算されません。
ui-issue-dns-timeout = 10分間確認がなかったため申請をキャンセルしました。追加したレコードは削除できます。
ui-issue-cloud = DNS · Cloudflare ({ $name })
ui-issue-early-note =
    { $days ->
       *[other] 証明書は { $days } 日後に期限切れになります。残り期間が有効期間の3分の1未満になると自動更新が始まります。頻繁な申請は認証局の制限にかかる場合があります。
    }
ui-issue-manual-early =
    { $days ->
       *[other] 証明書は { $days } 日後に期限切れになります。頻繁な申請は認証局の制限にかかる場合があります。
    }
ui-issue-renew-not-deployed = 新しい証明書は発行済みですが未配備です — { $reason }
ui-issue-renew-old = サイトは以前の証明書を使用中です。
ui-issue-site-failed = サイトは引き続き HTTP のみです。
ui-issue-site-edit = サイトを編集…
ui-cert-chain = 証明書チェーン（PEM）
ui-cert-chain-note = サイト証明書を先頭に置き、中間証明書を続けてください。
ui-cert-private = 秘密鍵（PEM）
ui-cert-chain-hint = 証明書チェーンをペーストまたはファイルを選択
ui-cert-private-hint = 秘密鍵をペーストまたはファイルを選択
ui-cert-private-note = 暗号化されていない RSA または ECDSA（P-256、P-384）。秘密鍵はこのホストのみに保存され、アップロード後は表示できません。
ui-cert-replace-note =
    { $count ->
       *[other] 使用中のサイトは { $count } 件です。検証後に nginx を再読み込みします。検証失敗時は次のサイトで元の証明書を維持します。{ $sites }
    }
ui-cert-replace-anyway = このまま置換
ui-cert-delete-title = 証明書 { $name } を削除しますか？
ui-cert-delete-detail = このホストから証明書と秘密鍵を完全に削除します。
ui-cert-trust = 信頼
ui-cert-untrusted = ブラウザがこの証明書を信頼しない可能性があります
ui-cert-replaced =
    { $days ->
       *[other] 置換しました。新しい証明書は { $days } 日後に期限切れになります。
    }
ui-cert-unused = この証明書を使用するサイトはありません。

manage-site-root-mounted = サイトを削除しました。マウントがあるか、その可能性があるためディレクトリは残しました。
manage-site-root-referenced = サイトを削除しました。他のサイトが使用中の可能性があるためディレクトリは残しました。
manage-site-command = ホストでサイト管理コマンドを実行できませんでした。

ui-site-reread = ホストから再読み込み
ui-cert-reused = 保存済みの証明書を選択しました。元の関連付けは変更していません。

monitor-agent-pending-sites = エージェントの置換や削除前に、保留中のサイト変更を元に戻してください。
monitor-agent-missing-flock = エージェントの置換や削除には flock が必要です。先に util-linux をインストールしてください。

manage-issue-start = 証明書を申請
manage-issue-renew = 証明書を更新
manage-issue-deploy = 証明書の配備を再試行
manage-issue-create = DNS レコードを作成
manage-issue-remove = DNS レコードを削除
manage-issue-probe = HTTP 検証ファイルにアクセスできません。サイトとリダイレクトを確認してください。
manage-issue-wildcard = ワイルドカード証明書には DNS 検証が必要です。
manage-issue-limit = 認証局の申請上限に達しました。表示された時刻以降に再試行してください。
manage-issue-auth = 認証局がドメイン所有権を確認できませんでした。
manage-issue-dns-timeout = DNS 検証がタイムアウトしました。
manage-issue-ca-unreachable = 認証局に接続できません。
manage-issue-ca-response = 認証局から無効な応答がありました。
manage-issue-timeout = 証明書の注文がタイムアウトしました。
manage-issue-aborted = 証明書の申請をキャンセルしました。
manage-issue-restarted = 発行中にエージェントが再起動しました。
manage-issue-storage = ホスト上の証明書ファイルを読み取りまたは保存できません。
manage-issue-deployment = 証明書の配備に失敗しました。
manage-issue-reload = nginx が証明書を再読み込みできません。配備を再試行してください。
manage-issue-bind = 証明書をサイトに関連付けられませんでした。
manage-issue-token = 選択した Cloudflare トークンは使用できません。プラットフォームシークレットと変数名を確認してください。
manage-issue-provider = Cloudflare が TXT レコードを作成できません。ゾーンとトークンの権限を確認してください。
manage-issue-mismatch = エージェントの DNS レコード名が申請ドメインと一致しないため、申請を停止しました。
manage-issue-save = ローカルの DNS 更新設定を保存できません。更新前に証明書を確認してください。

ui-issue-apply = 申請
ui-issue-domains = 1行に1ドメインを入力してください。ワイルドカードには DNS 検証が必要です。
ui-issue-invalid = 異なるドメインを100件まで入力できます。国際化ドメインには Punycode を使用してください。
ui-issue-validation = 検証方法
ui-issue-http = ファイル検証
ui-issue-dns = DNS 検証
ui-issue-file-note = サイトのポート80で検証に応答する必要があります。期限前にエージェントが証明書を更新します。
ui-issue-cloud-note = このデバイスが Cloudflare レコードを追加し、接続時に更新します。トークンはこのデバイスに残ります。
ui-issue-manual-note = DNS プロバイダで TXT レコードを追加します。期限前に手動更新が必要です。
ui-issue-platform = DNS プロバイダ
ui-issue-manual = 手動でレコードを追加
ui-issue-email = 連絡先メール（任意）
ui-issue-email-note = 認証局から期限やアカウントに関する通知が届く場合があります。
ui-issue-email-error = 有効なメールアドレスを入力してください。
ui-issue-staging = 先にステージング環境で試す
ui-issue-terms = 証明書を申請すると Let’s Encrypt の加入者契約に同意したものとみなされます。
ui-issue-probe = 検証パスを確認
ui-issue-account = アカウントを準備
ui-issue-order = 注文を作成
ui-issue-validate = 認証局のドメイン検証待ち
ui-issue-finalize = 証明書を発行
ui-issue-download = 証明書をダウンロード
ui-issue-deploy = nginx に配備
ui-issue-waiting = DNS レコード待ち
ui-issue-remaining =
    { $minutes ->
       *[other] 残り { $minutes }分{ $seconds }秒。時間切れで申請は失敗します。
    }
ui-issue-records =
    { $count ->
       *[other] DNS プロバイダで次の { $count } 件の TXT レコードを追加し、同名のレコードはすべて残してください。
    }
ui-issue-name-value = 名前 / 値
ui-issue-copy =
    { $index ->
       *[other] { $name } の TXT レコード { $index } の値をコピー
    }
ui-issue-cancel = 申請をキャンセル
ui-issue-continue = 追加済み、続行
ui-issue-pending = 5分経過後も一部の TXT レコードが見つかりません。DNS の反映には時間がかかる場合があります。
ui-issue-force = このまま続行
ui-issue-wait = 待機を続ける
ui-issue-checking = DNS の反映待ち…
ui-issue-created =
    { $count ->
       *[other] Cloudflare で TXT レコードを { $count } 件追加
    }
ui-issue-done = 証明書を発行しました。
ui-issue-saved = 残り期間が有効期間の3分の1未満になるとエージェントが自動更新します。サイトの HTTPS 設定で証明書を選択してください。
ui-issue-cleanup = 次の TXT レコードは不要になったため削除できます。
ui-issue-test-done = ステージング申請に成功しました。
ui-issue-test-note = 検証と発行に成功しました。ブラウザはテスト証明書を信頼しないため保存していません。
ui-issue-production = 本番環境で申請
ui-issue-undeployed = 証明書を発行・保存しましたが未配備です — { $reason }
ui-issue-no-output = 今回の配備では nginx の出力がありませんでした。
ui-issue-undeployed-note = サイトは元の証明書を使用中です。再申請せずに設定を修正して配備を再試行してください。
ui-issue-deploy-retry = 配備を再試行
ui-issue-retry = 再申請
ui-issue-probe-error = { $domain } の検証パスが { $status } を返しました。
ui-issue-probe-missing = このドメイン用のサイトを作成するか、既存サイトに追加してください。
ui-issue-probe-note = サイトがポート80で待ち受け、/.well-known/acme-challenge/ を別の場所に転送していないか確認してください。
ui-issue-auth-note = DNS、CDN 設定、ファイアウォールのポート80へのアクセスを確認してください。ローカル検証では外部からの到達性は確認できません。
ui-issue-limit = 認証局がこのドメインの申請を制限しています。{ $time } 以降に再試行してください。
ui-issue-origin = Rokan · 発行済み
ui-issue-auto = 有効 · エージェントが毎日確認
ui-issue-cloud-auto = 有効 · ホスト接続中にこのデバイスが更新
ui-issue-manual-auto = 無効 · 手動更新が必要
ui-issue-manual-dns = DNS · 手動
ui-issue-last = 前回の更新
ui-issue-next = 次回の試行
ui-issue-ok = 成功
ui-issue-failed = 前回の更新失敗 — { $reason }
ui-issue-previous = サイトは現在の証明書を引き続き使用します。
ui-issue-early = 今すぐ { $name } を更新しますか？
ui-issue-replace = 置換すると自動更新が無効になります
ui-issue-replace-note = { $name } は Rokan で発行されました。置換すると発行元が「アップロード」に変わり、自動更新は停止します。
ui-issue-replace-go = 置換を続行
ui-issue-port = ファイル検証には HTTP ポート80が必要です。
ui-issue-site-save = 保存して証明書を申請
ui-issue-site-note = 保存後にファイル検証で申請
ui-issue-site-http = HTTP のみでサイトを保存
ui-issue-site-bind = 証明書を関連付けて HTTPS を有効化
ui-issue-site-conflict = 発行中にサイトが変わりました。証明書は保存されましたが自動では関連付けられていません。サイト設定で選択してください。
ui-issue-site-incomplete = 証明書の申請は未完了です。サイトは HTTP のみです。
ui-issue-resume = 申請を再開
ui-issue-progress = 進捗を表示
ui-issue-remote = 別のセッションが管理する申請です。進捗のみ表示できます。
ui-issue-running = 進行中
ui-issue-next-step = 未開始
ui-issue-redirected = HTTP リクエストは HTTPS にリダイレクトされます。
ui-issue-manual-renew = 期限前に手動更新してください。更新時は DNS プロバイダで新しいレコードを追加する必要があります。
ui-issue-probe-unreachable = ポート80に { $domain } のサイトがないか、検証ファイルに到達できません。注文は行われていません。
ui-issue-auth-dns = DNS レコードの名前と値を確認してください。同名の TXT レコードはすべて残してください。
ui-issue-probed = { $domains } の検証ファイルはポート80からアクセス可能です。
ui-issue-http-ready = { $name } はポート80で HTTP を提供中です。
ui-issue-next-note = 次回の自動試行は { $time } です。
ui-issue-copy-name =
    { $index ->
       *[other] TXT レコード { $index } の名前をコピー
    }
manage-issue-download = 証明書は発行済みですがチェーンが未保存です。元の注文から取得してください。
ui-issue-fetch = 取得して配備
ui-issue-plain = 証明書を関連付けるまでパスワードは HTTP で平文送信されます。
ui-issue-unsaved = DNS 更新設定をローカルに保存できず、自動更新は未設定です。
ui-issue-save-retry = 設定の保存を再試行
ui-issue-kept = 証明書を保存しました。サイトはまだ HTTP のみです。サイト設定で証明書を選択してください。
ui-issue-cancel-bind = 自動関連付けをキャンセルできませんでした。サイトの HTTPS 状態を確認してください。

manage-security-install = fail2ban をインストール
manage-security-ban = アドレスをブロック
manage-security-unban = ブロックを解除
manage-security-jail = ブロックルールを変更
manage-security-allow = 許可リストを更新
manage-ssh-settings = SSH 設定を更新
manage-ssh-restore = SSH 設定を復元できません。接続を維持して SSH 設定を確認してください。
manage-ssh-failed = SSH 設定を適用できませんでした。
manage-ssh-save-failed = SSH を更新しましたが新しいポートをローカルに保存できません。元のポートを開いたままにしてください。
manage-ssh-overridden = 他の設定ファイルが SSH 設定を上書きするため、変更を元に戻しました。
manage-ssh-password = この接続はパスワードまたはキーボード対話式認証です。パスワードログインを無効にする前に鍵で接続してください。
manage-ssh-pubkey = 公開鍵で接続中です。公開鍵ログインを有効にしておいてください。
manage-ssh-root = root で接続中のため root ログインは無効にできません。
manage-ban-current = 現在の接続元アドレスはブロックできません。
manage-ban-allowed = 許可リストにあるアドレスです。
manage-origin-unsupported = このホストの nginx は realip モジュールなしでビルドされており、訪問者の実アドレスを判別できません。
manage-origin-range = 信頼するプロキシの範囲 { $value } が無効です。
manage-ban-positive = 試行回数、監視期間、ブロック時間はすべて0より大きくしてください。
manage-ban-limit = ブロックを有効にする前にレート制限を有効にしてください。
manage-ban-pending = ブロックルールを更新できませんでした。同期を再試行してください。
manage-firewall-policy = 既定ポリシーを変更
manage-firewall-forward-add = ポート転送を追加
manage-firewall-forward-delete = ポート転送を削除
manage-firewall-ping = ping ポリシーを変更
manage-firewall-in = 受信
manage-firewall-out = 送信
manage-firewall-destination = 宛先 { $source }

ui-sec-title = セキュリティ
ui-sec-ssh = 有効な設定（sshd -T）
ui-sec-logs = ログイン履歴を表示
ui-sec-edit = 編集…
ui-sec-password = パスワードログイン
ui-sec-key = 公開鍵ログイン
ui-sec-root = root ログイン
ui-sec-keys = 鍵のみ
ui-sec-deny = 禁止
ui-sec-socket = このホストでは ssh.socket が接続を待ち受けています。
ui-sec-socket-detail = ポート変更時に ssh.socket と ssh.service を更新して再起動します。既存接続は維持されます。
ui-sec-matches = sshd_config の Match ブロックは一部のアカウントや接続元でこれらの既定値を上書きします。
ui-sec-no-ssh = SSH 設定を利用できません。
ui-sec-kbd = キーボード対話式ログインにも適用
ui-sec-kbd-method = キーボード対話式
ui-sec-port-note = ポートはカンマで区切ります。新ポートを検証し旧ポートを閉じるまで両方を開いておきます。
ui-sec-port-error = 1～65535 のポートを指定してください。現在のポートを残すか新しいポートを追加します。
ui-sec-apply = 適用
ui-sec-done = SSH 設定を適用しました。
ui-sec-keep = 今は両方のポートを開いたままにしてください。
ui-sec-switch =
    { $port ->
       *[other] ポート { $port } を検証して保存しました。旧ポートを閉じる前に再接続してください。
    }
ui-sec-ready =
    { $port ->
       *[other] ポート { $port } で接続中です。
    }
ui-sec-old =
    { $port ->
       *[other] ポート { $port } はまだ待受中です。
    }
ui-sec-close-old =
    { $port ->
       *[other] 旧ポート { $port } を閉じる
    }
ui-sec-remove-rule =
    { $port ->
       *[other] ポート { $port } を許可するファイアウォールルールも削除
    }
ui-sec-later = 後で
ui-sec-failed =
    { $port ->
       *[other] ポート { $port } での接続に失敗し、変更を元に戻しました。
    }
ui-sec-check =
    { $port ->
       *[other] sshd は引き続きポート { $old } で待ち受けています。クラウドのセキュリティグループまたは上流のファイアウォールがポート { $port } を許可しているか確認してください。
    }
ui-sec-overridden = これらのファイルは Rokan の設定より先に読まれます。sshd は最初に読み取った値を使用します。
ui-sec-time =
    { $n ->
       *[other] 残り { $n }秒
    }
ui-sec-missing = このホストに fail2ban がありません
ui-sec-install-note = fail2ban はログイン失敗などのログに基づき送信元を自動ブロックします。既定では10分間に SSH で5回失敗すると1時間ブロックします。
ui-sec-epel-note = このシステムでは EPEL が fail2ban を提供します。先に epel-release をインストールして EPEL を有効にします。
ui-sec-rhel = このシステムでは EPEL が fail2ban を提供します。Red Hat の手順で EPEL を有効にし、更新してください。
ui-sec-epel = EPEL を有効化してインストール…
ui-sec-confirm-epel = EPEL を有効にして fail2ban をインストールしますか？
ui-sec-repo = epel-release で Fedora が管理する EPEL リポジトリを追加し、fail2ban をインストールします。
ui-sec-enable = 有効化してインストール
ui-sec-old-version = ルールとブロックの管理には 0.11 以降に更新してください。
ui-sec-installing = fail2ban をインストール中…
ui-sec-installed = fail2ban をインストールして起動しました。
ui-sec-install-failed = fail2ban をインストールできませんでした。
ui-sec-start-failed = fail2ban をインストールしましたが起動できませんでした。
ui-sec-enable-failed = fail2ban をインストールしましたが自動起動を有効にできませんでした。
ui-sec-running = 実行中
ui-sec-stopped = 停止中
ui-sec-count =
    { $n ->
       *[other] ブロック中のアドレス { $n } 件
    }
ui-sec-rules = ルール
ui-sec-name = 名前
ui-sec-attempts = 試行回数
ui-sec-window = 監視期間
ui-sec-duration = ブロック時間
ui-sec-active = ブロック中
ui-sec-enabled = 有効化
ui-sec-repeat = 繰り返し違反
ui-sec-manual = 手動ブロック
ui-sec-other = その他
ui-sec-site = サイト { $name }
ui-sec-rule-edit = ルールを編集
ui-sec-rule-note = 監視期間内にしきい値に達すると送信元をブロックします。
ui-sec-bans = ブロック一覧
ui-sec-search = アドレスを検索
ui-sec-address = アドレス
ui-sec-at = ブロック日時
ui-sec-left = 残り
ui-sec-permanent = 無期限
ui-sec-nginx = サイト内（403）
ui-sec-unban = 解除
ui-sec-ban = ブロック
ui-sec-add-ban = 手動でブロック…
ui-sec-ban-hint = 無期限にブロックするにはファイアウォールに拒否ルールを追加してください。
ui-sec-partial =
    { $n ->
       *[other] 一覧を省略しました。全 { $n } 件です。
    }
ui-sec-allow = 許可リスト
ui-sec-all = 全ルールに適用
ui-sec-add = 追加…
ui-sec-range = アドレスまたはネットワーク
ui-sec-added = 現在のアドレス { $address } を許可リストに追加しました。
ui-sec-nat = このアドレスからのログイン失敗はブロック対象外です。NAT や共有ゲートウェイ経由で他の人も同じアドレスを使う場合があります。
ui-sec-undo = 取り消す
ui-sec-remove = 許可リストから { $address } を削除しますか？
ui-sec-remove-note = 現在の接続で使用中のアドレスです。削除後にログイン失敗が続くとブロックされる場合があります。
ui-sec-note = ブロックはアドレスセットを使用し、ファイアウォールルールには表示されません。
ui-sec-logins = SSH ログイン · 過去7日間
ui-sec-journal = ホストのログから読み取り、保存しません
ui-sec-truncated =
    { $n ->
       *[other] 最新 { $n } 件のみ集計し、それ以前の記録は読み取っていません。
    }
ui-sec-loading = SSH ログイン履歴を読み込み中…
ui-sec-empty = 過去7日間の SSH ログインはありません。ホストのログ保持期間が短い場合があります。
ui-sec-ok =
    { $n ->
       *[other] 成功 { $n } 件
    }
ui-sec-fail =
    { $n ->
       *[other] 失敗 { $n } 件
    }
ui-sec-attackers = 失敗回数の多い接続元
ui-sec-last =
    { $n ->
       *[other] 失敗 { $n } 回 · 最終 { $time }
    }
ui-sec-banned = ブロック中
ui-sec-recent = 最近のログイン成功
ui-sec-in = 受信
ui-sec-out = 送信
ui-sec-direction = 方向
ui-sec-target = 宛先
ui-sec-unsupported = このバージョンの firewalld は送信ルールに未対応です。
ui-sec-forward = ポート転送
ui-sec-add-forward = 転送を追加
ui-sec-external = 外部ポート
ui-sec-dest = 宛先アドレス
ui-sec-port = 転送先ポート
ui-sec-local = ローカル
ui-sec-loopback = ローカル転送では宛先を空欄にしてください。
ui-sec-docker = このホストでは Docker が実行中です。アドレス変換ルールが競合する可能性があります。
ui-sec-masq = 他ホストへの転送では、戻りの通信にこのホストでのアドレス変換を使用します。
ui-sec-policy = 既定ポリシー
manage-firewall-default = 標準
ui-sec-zone = 既定ゾーン { $zone } のターゲット
ui-sec-reload = firewalld を再読み込みすると実行時のみのルールは失われます。
ui-sec-dns = 送信を拒否する場合は DNS、パッケージリポジトリ、その他の必要なサービスに送信許可ルールを追加してください。
ui-sec-ping = ping をブロック
ui-sec-unping = ping を許可
ui-sec-ping-note = このホストは ICMP エコー要求に応答しなくなります。一部の監視ツールは稼働確認に ping を使います。
ui-sec-inversion = 先にこのゾーンの ICMP ブロック反転を無効にしてください。
ui-sec-service = 「サービス」で { $name } を表示
ui-sec-origin = 送信元
ui-sec-proxy = サイトは CDN またはプロキシの背後にある
ui-sec-real = ログ、レート制限、ブロックに訪問者の実アドレスを使用します。
ui-sec-provider = プロキシ
ui-sec-custom = カスタム
ui-sec-cloud = Cloudflare のアドレス範囲は Rokan とともに更新されます。
ui-sec-ranges = プロキシアドレス
ui-sec-ranges-note = 1行に1アドレスまたはネットワーク。これらのプロキシからの要求にのみ X-Forwarded-For を使用します。
ui-sec-limit = レート制限の繰り返し超過をブロック
ui-sec-need = 先に「セキュリティ」で fail2ban をインストールしてください。
ui-sec-web = ファイアウォールで送信元をポート80と443でブロックします。
ui-sec-web-proxy = nginx はブロックした訪問者に 403 を返します。
ui-sec-not-running = 先に「サービス」で fail2ban を起動してください。
ui-sec-ssh-changes = 他のアカウントやログイン方法に影響する場合があります。
ui-sec-firewall-target = 送信元 / 宛先
ui-sec-close-error = 新しいポートは開いたままです。再試行前に SSH 設定を確認してください。
manage-fw-save-runtime = 実行時ルールと永続ルールが異なります。実行時ルールを永続設定に保存してから再試行してください。
manage-fw-policy-lockout =
    { $port ->
       *[other] この受信ポリシーはポート { $port } への新規 SSH 接続を遮断する可能性があります。検証失敗時は60秒以内に復元されます。
    }
manage-security-restore = fail2ban を復元できません。設定と有効な jail を確認してください。
manage-security-failed = fail2ban の操作に失敗しました。
manage-security-conflict = セキュリティ設定が変わりました。ページを更新してください。
manage-ban-rejected = サイトは保存されましたが fail2ban 設定の検証に失敗し、ブロックルールは更新されませんでした。
ui-sec-block-ping = ping をブロックしますか？
ui-sec-ban-duration = 期間
ui-sec-zone-accept = 許可
ui-sec-zone-reject = 拒否
ui-sec-direct = 直接接続
ui-sec-output = 詳細を表示
ui-sec-mail = 送信メールをブロック
manage-override-password = 設定を復元しました。別の設定がパスワードログインを上書きしています。
manage-override-key = 設定を復元しました。別の設定が公開鍵ログインを上書きしています。
manage-override-root = 設定を復元しました。別の設定が root ログインを上書きしています。
manage-override-port = 設定を復元しました。別の設定が待受ポートを上書きしています。
ui-sec-limit-summary =
    { $rate ->
       *[other] 毎秒 { $rate }、バースト { $burst }
    }
ui-sec-ban-summary =
    { $count ->
       *[other] { $seconds }秒間に { $count } 回で { $duration } ブロック
    }
manage-ban-restore = ブロックルールの同期と元の fail2ban 設定の復元に失敗しました。設定と有効な jail を確認してください。

manage-install-failed-stale = 必要なパッケージが見つかりません。リポジトリの索引が古い可能性があります。
manage-install-failed-locked = 別のパッケージマネージャーが実行中です。後で再試行してください。
manage-install-failed-signature = パッケージ署名の検証に失敗しました。ホストのリポジトリ設定を確認してください。
manage-install-failed-untrusted-key = nginx.org の署名鍵が Rokan 内蔵のどの指紋とも一致しません。リポジトリファイルを書き込まずにインストールを停止しました。
manage-install-failed-other = インストール失敗。詳細は出力を確認してください。
manage-install-note-repo-unsupported = nginx.org はこの OS バージョンに未対応です。システムリポジトリに切り替えました。
manage-install-note-repo-unreachable = nginx.org に接続できず、システムリポジトリに切り替えました。
manage-install-note-include = nginx.conf で Rokan のサイトディレクトリを有効にしました。元のファイルは { $path } に保存しました。
manage-include-done = Rokan のサイトディレクトリを有効にしました。元のファイルは { $path } に保存しました。
manage-include = Rokan のサイトディレクトリを有効化
manage-package-install = パッケージをインストール
manage-package-update = パッケージを更新
manage-package-check = 更新を確認
ui-package-upgrade-and-install = システムを更新してインストール…
ui-upgrade-confirm-title = システム全体を更新しますか？
ui-upgrade-confirm-body = pacman -Syu はホストの全パッケージを更新します。カーネルも更新され、再起動が必要になる場合があります。取り消せません。
ui-upgrade-confirm-action = 更新してインストール
ui-upgrade-confirm-update = システムを更新
ui-include-confirm-title = Rokan のサイトディレクトリを有効化
ui-include-confirm-body = { $path } の http ブロック末尾に次の行を追加します。先に元のファイルをバックアップします。nginx -t が成功した場合のみ適用し、失敗時は自動復元します。
ui-include-confirm-action = nginx.conf を変更
ui-include-manual = Rokan では nginx 設定を自動変更できません（{ $reason }）。次の行を手動で http ブロックに追加し、更新してください。
ui-include-no-http = http ブロックが nginx.conf の外にあります
ui-include-other-main = メイン設定が /etc/nginx/nginx.conf ではありません
ui-firewall-absent = このホストには ufw も firewalld もありません
ui-firewall-install = { $name } をインストール
ui-firewall-installed-inactive = インストール済みですが無効です。
ui-package-source-official = 提供元 nginx.org
ui-package-source-system = 提供元 システムリポジトリ
ui-package-official-note = nginx.org リポジトリは自動セキュリティ更新の対象外です。定期的に更新を確認してください。
ui-package-check = アップデートを確認
ui-package-checking = 確認中…
ui-package-latest = 最新バージョンです
ui-package-available = 更新可能 { $version }
ui-package-update = 更新
ui-package-upgrade-system = システムを更新…
ui-package-checked-at = 最終確認 { $time }
ui-site-package-arch = pacman で Arch 公式リポジトリから nginx をインストールし、自動起動を有効にします。他のソフトウェアは更新しません。
ui-fw-cloud-note = クラウドのセキュリティグループがアクセスを制限する場合があります。
ui-fw-install-note =
    { $port ->
       *[other] ファイアウォール有効化時は先に現在の SSH ポート { $port } を許可し、新規接続を検証します。
    }
ui-fw-installing = { $name } をインストール中…
ui-package-install-error = インストール失敗 — { $reason }
ui-package-check-error = 更新を確認できませんでした。
ui-package-update-error = 更新に失敗しました。
ui-package-stale-note = pacman は現在のパッケージ一覧を使用します。インストール前にシステム全体を更新できます。
ui-package-signature = パッケージ署名の検証に失敗しました。
ui-package-keyring = ホストのターミナルでこのコマンドを実行してキーリングを更新し、再試行してください。
ui-package-untrusted-note = 後で再試行するか、ホストから nginx.org までの経路に改ざんがないか確認してください。
ui-package-upgrading = システムを更新して { $name } をインストール中…
ui-package-upgrade-running = システムを更新中…
ui-package-upgrade-note = ページを離れたり切断したりしてもホスト上で更新が続きます。
ui-package-upgraded = システムを更新しました。
ui-package-upgraded-installed = システムを更新し、{ $name } をインストールして起動しました。
ui-package-reboot = カーネルを更新した場合はホストを再起動すると新しいカーネルが使われます。
ui-package-updating = { $name } を更新中…
ui-package-updated = { $name } を更新しました。
ui-package-nginx-restart = 新バージョンが nginx -t に合格すると nginx が再起動します。
ui-package-fail2ban-restart = 更新後に fail2ban を再起動します。既存のブロックは維持されます。
ui-package-nginx-invalid = nginx を { $version } に更新しましたが、設定が nginx -t に失敗したため再起動していません。
ui-package-nginx-old = 旧バージョンが引き続き応答しています。設定を修正して「サービス」で nginx を再起動してください。
ui-include-needed = メイン設定に Rokan のサイトディレクトリが含まれていません。
ui-include-reverted = 新しい設定が nginx -t に失敗したため元の nginx.conf を復元しました。
activity-management-interrupted = { $name } · { $action } · { $target } · 中断されました。結果は不明です。
activity-management-started = { $name } · { $action } · { $target } · 開始
manage-package-upgrade = システムを更新
manage-package-upgrade-install = システムを更新してインストール
manage-install-failed-upgrade-required = システム更新が保留中です。単独のインストールでは部分更新になる可能性があります。先にシステムを更新してください。
manage-check-failed-other = 更新を確認できません。詳細は出力を確認してください。
manage-update-failed-other = 更新に失敗しました。詳細は出力を確認してください。
ui-sync-open = 同期入力
ui-sync-title =
    { $n ->
       *[other] { $n } セッションに入力を同期しますか？
    }
ui-sync-local = ローカルセッション
ui-sync-remote = リモートセッション
ui-sync-start = 同期を開始
ui-sync-active =
    { $n ->
       *[other] 入力同期 · { $n } セッション
    }
ui-sync-edit = 対象を変更…
ui-sync-stop = 同期を停止
ui-sync-stale = セッションが変わりました。対象を確認して再試行してください。
ui-quick-name = 名前
ui-quick-click = クリック時
ui-quick-fill = 挿入
ui-quick-direct = すぐに実行
ui-quick-group-help = グループを選択するか、新しい名前を入力してください。
ui-panel-commands = コマンド
ui-quick-filter = コマンドを絞り込む
ui-quick-target = { $name } に送信
ui-quick-empty = クイックコマンドなし
ui-quick-empty-note = よく使うコマンドを保存し、クリックで挿入または実行できます。
ui-quick-create = クイックコマンドを追加…
ui-quick-no-results = 一致するコマンドなし
ui-quick-multiline = 改行や制御文字を含むコマンドはコマンドバーにのみ挿入できます。
ui-keep-off-short = セッション保持：オフ
ui-shot-troubleshoot = 診断
ui-monitor-interface-count =
    { $n ->
       *[other] インターフェイス { $n } 件
    }
ui-search-reveal = ファイルパネルで表示
ui-search-disk =
    { $percent ->
       *[other] ディスク使用率 { $percent }
    }
ui-search-memory =
    { $percent ->
       *[other] メモリ使用率 { $percent }
    }
ui-log-export-failed = 診断ログをエクスポートできませんでした
ui-empty-configs =
    { $n ->
       *[other] 検出した設定 { $n } 件
    }
ui-welcome-configs =
    { $n ->
       *[other] 設定 { $n } 件
    }
hosts-column-kernel = カーネルバージョン
ui-host-load = 1 / 5 / 15分の負荷 { $values }
ui-running-for = 稼働時間 { $time }
ui-monitor-partial = 他の指標は更新中です。SSH 接続は有効です。
ui-monitor-updated =
    { $seconds ->
       *[other] { $seconds }秒前に更新
    }
ui-monitor-stopped =
    { $seconds ->
       *[other] { $seconds }秒前に更新停止
    }
ui-monitor-fetching = 監視データを取得中
ui-monitor-error-row = データ取得不可 · { $reason }
ui-transfers-total-progress =
    { $percent ->
       *[other] 全体の進捗 { $percent }
    }
activity-detail-key = SSH 鍵 { $key }
activity-detail-alert = 警告
activity-disk-usage =
    { $percent ->
       *[other] { $name } · { $path } 使用率 { $percent }
    }
ui-tray-quit = Rokan を終了
ui-tray-lock-disabled = 先に「設定」でロック用パスワードを設定してください。
ui-tray-today =
    { $n ->
       *[other] 本日の呼び出し { $n } 回
    }
ui-lock-notifications =
    { $n ->
       *[other] 通知 { $n } 件
    }
ui-auto-collapse-hint = 幅が足りない場合は詳細、サイドバーの順に折りたたむ
ui-pin-metrics-hint = ドラッグで並べ替え、1～3 個選択
ui-pin-preview = プレビュー
ui-pin-preview-hint = 下の設定に合わせて更新
ui-pin-example = 例
ui-pin-zoom = 3 倍に拡大
ui-pin-minimum = 少なくとも 1 項目を表示
ui-pin-position = { $name }、{ $n } 番目
ui-pin-left-right = 左から右
ui-pin-outer-inner = 外側から内側
ui-settings-font-size = 文字サイズ
ui-scrollback-hint = 1,000～100,000（1,000 刻み）
    .windows = 1,000～100,000 · 1,000 刻み
ui-osc52-write-hint = ホスト上のプログラム（tmux、vim）がこの Mac のクリップボードに書き込めるようにします。
    .windows = ホスト上のプログラム（tmux、vim）がこの PC のクリップボードに書き込めるようにします。
    .linux = ホスト上のプログラム（tmux、vim）がこのコンピューターのクリップボードに書き込めるようにします。
ui-shortcut-window = ウインドウとパネル
ui-shortcut-zoom = 拡大／縮小
ui-shortcut-panes = タブとペイン
ui-shortcut-focused = ターミナルにフォーカスがあるとき
ui-shortcut-default = 標準 { $key }
ui-about-software = ソフトウェア更新
ui-about-credits = ライセンスと謝辞
ui-about-license = ライセンス
ui-about-license-hint = Rokan は GPL-3.0 で配布されます
ui-about-view-license = ライセンスを表示
ui-about-components = オープンソースコンポーネント
ui-about-components-missing = このバージョンのオープンソースコンポーネント一覧はまだ公開されていません
ui-about-view-all = すべて表示
ui-key-state-deployed = ホストに追加済み
ui-key-related = 関連ホスト
ui-key-source = 読み込み元
ui-key-private = 秘密鍵
keys-source-generated = Rokan で生成
keys-source-imported = ファイルからインポート
keys-source-unknown = 取得元不明
keys-encrypted = 暗号化
ui-known-host-type = 鍵の種類
ui-copy-fingerprint = 指紋をコピー
ui-security-set-warning = 以前のキーチェーンのバックアップには、パスワードで保護されていないマスターキーが残っています。パスワードを忘れた場合、復旧キーがないと保存済みのログイン情報を復旧できません。
    .windows = 以前の Windows 資格情報のバックアップには、パスワードで保護されていないマスターキーが残っています。パスワードを忘れた場合、復旧キーがないと保存済みのログイン情報を復旧できません。
    .linux = 以前のキーリングのバックアップには、パスワードで保護されていないマスターキーが残っています。パスワードを忘れた場合、復旧キーがないと保存済みのログイン情報を復旧できません。
ui-backup-restore-question = バックアップから復元しますか？
ui-editor-test-via = { $jump } 経由
ui-import-commit = 選択したホストをインポート
import-status-create = インポート予定
import-status-existing = 既存のためスキップ
import-status-overwrite = 既存のため上書き
import-status-skip = スキップ予定
import-status-user = インポートします。接続時にユーザー名を入力してください。
import-status-key = インポートします。秘密鍵がないため接続時に鍵を選択してください。
import-status-match = 未対応の Match 条件
ui-prompt-hostkey-note = 「{ $name }」への初回接続です。指紋は未保存です。信頼する前にサーバー管理者に指紋を確認してください。
ui-prompt-hostkey-save = 信頼するとホストの指紋を保存します
ui-hostkey-changed-title = ホストの指紋が変更されました
ui-hostkey-changed-note = 「{ $name }」の指紋が保存済みの記録と異なります。ホスト鍵が更新されたか、なりすましの可能性があります。新しい指紋をサーバー管理者に確認してください。
ui-hostkey-saved = 保存日 { $date }
ui-login-no-password = このホストのパスワードは保存されていません。
login-rejected = 試したログイン方法はホストに拒否されました
login-incomplete = 認証が完了しませんでした
ui-host-login-reason = ログイン失敗 · { $reason }
ui-host-authenticating = 認証中
ui-session-lost = 切断済み
ui-session-keeping = セッション保持が有効です
ui-session-retry = 再接続
ui-session-retry-now = 今すぐ再接続
ui-session-retry-failed = 再接続失敗
ui-session-retry-note = { $reason }。ターミナルの出力は保持されています。入力は一時的に利用できません。
ui-import-wildcards = ワイルドカード設定は個別のホストとしてインポートできません
ui-transfers-filter = 転送を絞り込む
ui-transfers-status = 状態
ui-transfers-connection = 接続
ui-transfers-reuse = 共有 SSH 接続
ui-transfers-progress = 進捗
ui-transfers-transferred = 転送済み
ui-transfers-resolve = 競合を解決…
ui-transfers-replace = ファイルを置換
ui-transfers-conflict-download = ダウンロードするファイル
ui-transfers-conflict-upload-note = リモートフォルダ { $path } に同名のファイルがあります。アップロードで置き換えると元に戻せません。
ui-transfers-conflict-download-note = ローカルフォルダ { $path } に同名のファイルがあります。ダウンロードで置き換えると元に戻せません。
ui-forwards-filter = ポート転送を絞り込む
ui-forwards-all = すべてのポート転送
ui-forwards-start-all = すべて開始
ui-forwards-stop-all-idle = これらのポートを通る接続は切断されます。
ui-forwards-quoted = 「{ $name }」
ui-forwards-disconnected = ホスト切断済み
ui-forward-disconnect = 切断時
ui-forward-types = ポート転送の種類
ui-forward-occupied = 「{ $name }」が使用中
ui-forward-occupied-port =
    { $port ->
       *[other] ローカルポート { $port } は使用中です。別のポートを選んで保存してください。
    }
containers-stop-ports =
    { $extra ->
       *[other] コンテナ内のサービスが停止し、ポート { $extra } を通る既存の接続は切断されます。
    }
containers-stop-button = コンテナを停止
containers-down-networks = { " " }削除するプロジェクトネットワークには { $names } が含まれます。
containers-down-volumes = { " " }保持する名前付きボリュームには { $names } が含まれます。
containers-image-in-use = { $names } が使用中です。先にコンテナを削除してください。
containers-network-in-use =
    { $n ->
       *[other] 接続中のコンテナ { $n } 件。ネットワークの削除前に切断または削除してください。
    }
ui-container-project = Compose プロジェクト
ui-container-cleanup = 整理
ui-container-no-users = なし
ui-container-volume-count =
    { $n ->
       *[other] ボリューム { $n } · 使用中 { $used }
    }
ui-container-volume-hint = 「—」はドライバがサイズを返さないことを示します
ui-container-offline = { $host } は切断されています
ui-container-last = 最終接続 { $when }。コンテナを表示するには接続してください。
ui-container-connect = コンテナを表示するには接続してください。
ui-container-image-hint = リポジトリとタグを入力してください。既定のタグは latest です。
ui-container-layers-progress =
    { $n ->
       *[other] レイヤー { $n } · 完了 { $done }
    }
ui-container-layer-exists = 既存
ui-container-layer-done = 完了
ui-container-layer-download = ダウンロード中
ui-container-layer-wait = 待機中
ui-container-layer-extract = 展開中
ui-container-layer-verify = 検証中
ui-container-layer-downloaded = ダウンロード済み
ui-container-pull-failed = 取得に失敗しました。リポジトリとタグを確認してください。非公開の場合は先にホストで docker login を実行してください。
ui-container-pull-tag = タグ { $tag } がありません。タグを確認し、非公開リポジトリの場合はホストで docker login を実行してください。

error-cloud-locked = Rokan はロックされています。先にロックを解除してください。
error-cloud-unauthorized = ログインが無効になりました。再度ログインしてください。
error-cloud-too-large = バックアップが上限の 64 MiB を超えています。
error-cloud-rate-limited = 要求が多すぎます。後で再試行してください。
error-cloud-not-found = バックアップまたはペアリングは既に利用できません。
error-cloud-server = クラウドサービスを利用できません。
error-cloud-network = クラウドサービスに接続できませんでした。
error-cloud-format = クラウドデータまたはペアリングコードが無効です。
error-cloud-storage = 保存されたクラウドセッションにアクセスできません。
error-cloud-login = ログインリンクが無効か期限切れです。
error-cloud-changed = バックアップ中にデータが変わりました。再試行してください。
error-access-paused = このアクセスキーは一時停止中です。
error-cloud-upgrade = このバージョンはクラウドサービスのサポート対象外です。
error-cloud-quota = クラウドバックアップの上限に達しました。
error-cloud-plan = サブスクリプションが必要です。
error-cloud-backup-missing = バックアップが見つかりません。
error-cloud-busy-no-delay = 転送枠がすべて使用中です。しばらくして再試行してください。
error-cloud-busy =
    { $seconds ->
       *[other] 転送枠がすべて使用中です。{ $seconds }秒後に再試行してください。
    }
error-cloud-invalid-code = ログインコードが期限切れか無効です。再度ログインしてください。
error-cloud-corrupt = バックアップが破損しています。別のバージョンをお試しください。
error-cloud-invalid-device = デバイス名が拒否されました。名前を確認して再試行してください。
error-cloud-invalid-backup = サーバーがバックアップファイルを検証できませんでした。
error-cloud-invalid-pairing = ペアリングデータが無効です。最初からやり直してください。
error-cloud-bad-request = サーバーが要求形式を拒否しました。
error-cloud-refresh = バックアップをアップロードしましたが一覧を更新できません。再度一覧を更新してください。
ui-cloud-account = アカウントとバックアップ
ui-cloud-login = ログイン…
ui-cloud-signout = ログアウト
ui-cloud-retry-signout = ログアウトを再試行
ui-cloud-signed-out = 未ログイン
ui-cloud-intro = ホスト、鍵、認証情報、設定を暗号化して自動バックアップします。アカウントがなくても全機能を利用できます。
ui-cloud-signed-in = この Mac でログイン中
    .windows = この PC でログイン中
    .linux = このコンピューターでログイン中
ui-cloud-encryption = エンドツーエンド暗号化
ui-cloud-method = 暗号化方式
ui-cloud-enabled = 有効
ui-cloud-method-note = アップロード前にこの Mac で暗号化します。Rokan はバックアップを読み取れません。
    .windows = アップロード前にこの PC で暗号化します。Rokan はバックアップを読み取れません。
    .linux = アップロード前にこのコンピューターで暗号化します。Rokan はバックアップを読み取れません。
ui-cloud-recover = データを復旧
ui-cloud-recover-note = 新しいデバイスでマスターキーを取得するには、復旧キーまたはログイン済みデバイスが必要です。どちらもなければバックアップを復号できません。
ui-cloud-backup = クラウドバックアップ
ui-cloud-auto = 自動バックアップ
ui-cloud-auto-note = 操作がない状態が10分続くと変更をバックアップします。間隔は最低1時間です。Rokan のロック中は一時停止します。
ui-cloud-last = 前回のバックアップ
ui-cloud-now = 今すぐバックアップ
ui-cloud-uploading = バックアップ中…
ui-cloud-success = { $time } · 成功
ui-cloud-failed = { $time } · 失敗
ui-cloud-skipped = { $time } · 未アップロード
ui-cloud-never = 未バックアップ
ui-cloud-retry-at =
    { $n ->
       *[other] { $time } に再試行 · { $n } / 3 回目
    }
ui-cloud-on-change = データ変更時に Rokan が再試行します。
ui-cloud-current = 最新 · バックアップする変更なし
ui-cloud-expired = セッション期限切れ · クラウドバックアップ一時停止中
ui-cloud-sign-in-again = 再ログイン…
ui-cloud-history = クラウドバックアップ
ui-cloud-five =
    { $n ->
       *[other] { $n } / 5
    }
ui-cloud-empty = クラウドバックアップはまだありません。
ui-cloud-retention = 1アカウントにつき最大5件。Rokan は最後にアップロードしたデータは4世代、他のデータはそれぞれ最新版を保持します。
ui-cloud-other = 他のデバイス
ui-cloud-old-key = 以前の復旧キーが必要です
ui-cloud-restore-row = 復元…
ui-cloud-delete = このバックアップを削除
ui-cloud-delete-title = このクラウドバックアップを削除しますか？
ui-cloud-delete-note = { $time } · { $device } · 取り消せません
ui-cloud-devices = 他のデバイス
ui-cloud-add = デバイスを追加
ui-cloud-add-open = デバイスを追加…
ui-cloud-add-note = 復旧用の24語を入力せず、ペアリングコードで新しいデバイスにマスターキーを送信します
ui-cloud-login-title = Rokan にログイン
ui-cloud-login-password = ログインするにはロック用パスワードを確認してください
ui-cloud-finishing = ログインを完了中…
ui-cloud-wait = ログイン待ち
ui-cloud-wait-note = 既定のブラウザでログインページを開きました。リンクは10分間有効です。
ui-cloud-reopen = 再度開く
ui-cloud-open-failed = ログインページを開けませんでした。ブラウザを開き直してください。
ui-cloud-pair-password = ペアリングコードで新しいデバイスにマスターキーを渡します。先にロック用パスワードを入力してください。
ui-cloud-pair-note = 新しいデバイスで同じ Rokan アカウントにログインし、「クラウドから復元」→「ペアリングコードを使用」を選択します。以下の QR コードをスキャンするかコードを入力してください。
ui-cloud-qr = ペアリング用 QR コード
ui-cloud-number = ペアリング番号
ui-cloud-key = キー
ui-cloud-remaining = 10分間有効、1回限り · 残り { $time }
ui-cloud-copy = ペアリングコードをコピー
ui-cloud-copy-link = リンクをコピー
ui-cloud-copy-failed = クリップボードにコピーできませんでした。再試行してください。
ui-cloud-timeout = ログインがタイムアウトしました
ui-cloud-timeout-note = ログイン要求は10分で期限切れになります
ui-cloud-restart-login = 再ログイン
ui-cloud-welcome = { $email } でログイン中
ui-cloud-other-data = 別のデバイスのデータがあります。そのデバイスで「デバイスを追加」を選び、ペアリングして復元してください。
ui-cloud-upgrade = 更新が必要 · クラウドバックアップ一時停止中
ui-cloud-upgrade-note = クラウドサービスはこのバージョンに対応しなくなりました
ui-cloud-quota = クラウドバックアップの上限に達しました
ui-cloud-quota-note = アップロード上限に到達 · { $time } 以降に再度バックアップできます
ui-cloud-manage = バックアップを管理
ui-cloud-paused = { $time } · 一時停止中
ui-cloud-failure = バックアップ失敗 · { $reason }
ui-cloud-done = バックアップ済み · { $time }
ui-cloud-off = 自動バックアップはオフです
ui-cloud-notice = クラウドバックアップに失敗しました
ui-cloud-notice-note = 3回連続で失敗 · { $reason }
ui-cloud-attention = 要対応
ui-cloud-local = この Mac のデータ
    .windows = この PC のデータ
    .linux = このコンピューターのデータ
ui-cloud-learn = 詳しく見る
ui-cloud-in-backup = このバックアップ
ui-cloud-on-mac = この Mac 上
    .windows = この PC 上
    .linux = このコンピューター上
ui-cloud-hosts = ホスト
ui-cloud-keys = SSH 鍵
ui-cloud-secrets = ログイン情報
ui-cloud-commands = クイックコマンド
ui-cloud-replace = この Mac の全データを置換します。Rokan を終了して開き直すと復元が完了します。現在のデータは自動保存され、7日以内なら復元を取り消せます。
    .windows = この PC の全データを置換します。Rokan を終了して開き直すと復元が完了します。現在のデータは自動保存され、7日以内なら復元を取り消せます。
    .linux = このコンピューターの全データを置換します。Rokan を終了して開き直すと復元が完了します。現在のデータは自動保存され、7日以内なら復元を取り消せます。
ui-cloud-restart = Rokan を終了して開き直すと復元が完了します。
ui-cloud-restart-more = 復元…
ui-cloud-restart-confirm = 復元
ui-cloud-different = 異なるマスターキー · 別のデータ
ui-cloud-restart-account = 復元するとアカウントからログアウトします。自動バックアップには再ログインが必要です。
ui-cloud-undo-words = 復元を取り消すには、この Mac の現在の復旧用単語が必要です。
    .windows = 復元を取り消すには、この PC の現在の復旧用単語が必要です。
    .linux = 復元を取り消すには、このコンピューターの現在の復旧用単語が必要です。
ui-cloud-restored = バックアップから復元済み · { $source }
ui-cloud-saved = 以前のデータを保存しました。7日以内なら復元を取り消せます。
ui-cloud-dismiss = 了解
ui-cloud-undo = 取り消す…
ui-cloud-undo-title = この復元を取り消しますか？
ui-cloud-undo-note = 以前のデータ（{ $time }）に戻し、Rokan を再起動します。現在のデータはローカルにバックアップします。
ui-cloud-undo-confirm = 取り消して再起動
ui-cloud-keys-paused =
    { $n ->
       *[other] バックアップのアクセスキー { $n } 件を一時停止中
    }
ui-cloud-keys-check = 有効化前に許可範囲を確認してください
ui-cloud-keys-enable = すべて有効化
ui-cloud-key-paused = 一時停止中
ui-cloud-key-enable = 有効にする
ui-cloud-restore = クラウドから復元
ui-cloud-restore-open = クラウドから復元…
ui-cloud-switch-account = アカウントを切り替え
ui-cloud-owner = { $email } のクラウドバックアップ
ui-cloud-downloading = バックアップをダウンロード中（{ $size }）…
ui-cloud-no-key = このデバイスにはまだこのバックアップのマスターキーがありません。
ui-cloud-restore-password = クラウドバックアップを開くにはこの Mac のロック用パスワードを入力してください。
    .windows = クラウドバックアップを開くにはこの PC のロック用パスワードを入力してください。
    .linux = クラウドバックアップを開くにはこのコンピューターのロック用パスワードを入力してください。
ui-cloud-enter-words = 復旧キーを入力
ui-cloud-use-code = ペアリングコードを使用
ui-cloud-code = ペアリングコード
ui-cloud-code-note = ログイン済みのデバイスで「設定」→「アカウントとバックアップ」→「デバイスを追加」を選択してください。
ui-cloud-scan = QR コードをスキャン…
ui-cloud-invalid-pair = コードが無効、期限切れ、または使用済みです。もう一方のデバイスで再生成してください。
ui-cloud-shot-timeout = ネットワーク接続がタイムアウトしました。
ui-close-other-tabs = ほかのタブを閉じる
ui-close-left-tabs = 左側のタブを閉じる
ui-close-right-tabs = 右側のタブを閉じる
ui-manage-choose = ホストを選択
ui-manage-no-hosts = ホストはまだありません
ui-manage-no-hosts-note = ホストを作成するとサービス、定期タスク、ログ、ファイアウォール、サイトを管理できます。
ui-manage-add = 新規ホスト
ui-manage-select-host = ホストを選択
ui-manage-select-note = 左上で管理するホストを選択してください。
ui-recovery-reminder = 先に復旧キーを保存してください
ui-recovery-reminder-note = クラウドバックアップは送信前にこの Mac で暗号化され、Rokan は読み取れません。ログイン済みのデバイスがない場合、新しい Mac でバックアップを開くには24語の復旧キーが必要です。
    .windows = クラウドバックアップは送信前にこの PC で暗号化され、Rokan は読み取れません。ログイン済みのデバイスがない場合、新しい PC でバックアップを開くには24語の復旧キーが必要です。
    .linux = クラウドバックアップは送信前にこのコンピューターで暗号化され、Rokan は読み取れません。ログイン済みのデバイスがない場合、新しいコンピューターでバックアップを開くには24語の復旧キーが必要です。
ui-recovery-reminder-show = 復旧キーを表示

ui-tip-local-terminal = SSH を使わずこの Mac でシェルを開きます。
    .windows = SSH を使わずこの PC でシェルを開きます。
    .linux = SSH を使わずこのコンピューターでシェルを開きます。
ui-tip-cert-issue = Let's Encrypt で証明書を発行します。ファイル検証なら自動更新されます。
ui-tip-cert-upload = 既存の証明書チェーンと秘密鍵をインポートします。自動更新されません。
ui-tip-cert-renew = 新しい証明書を申請し、nginx が稼働中でこの証明書を使っていれば再読み込みを試みます。
ui-tip-cert-replace = アップロードした証明書で置換します。発行済み証明書の自動更新は停止します。
ui-tip-cert-delete = 証明書と鍵をホストから削除します。サイトで使用中は削除できません。
ui-tip-jail-readonly = ここではルールの表示のみ可能です。
ui-tip-forward-bind = 127.0.0.1 はループバック、0.0.0.0 は全 IPv4 インターフェイスで待ち受けます。リモートのバインドは GatewayPorts が制御します。
ui-tip-forward-access = アクセス範囲はバインドアドレスで決まります。リモート転送ではサーバーの GatewayPorts 設定も適用されます。
ui-tip-jump = 踏み台ホストに接続してから接続先に進みます（ProxyJump）。
ui-tip-proxy = HTTP または SOCKS5 プロキシ経由でホストに接続します。
ui-tip-keepalive = アイドル時に切断されないよう定期的に信号を送ります。
ui-tip-encoding = ホストの出力が文字化けするときのみ変更してください。
ui-tip-startup = 新しいシェルごとに自動で入力・送信します。
ui-tip-auth-order = 成功するまで一覧の順に試します。
ui-tip-forward-agent = 信頼できるホストでのみ有効にしてください。ホストの root が鍵を使用できます。
ui-tip-deployments = ホストの authorized_keys に追加した公開鍵の記録です。
ui-tip-col-load = 1分間の平均負荷です。CPU コア数と比較してください。
ui-tip-col-latency = SSH キープアライブ要求の往復時間です。
ui-tip-col-network = 現在のダウンロード／アップロード速度です。
ui-tip-col-auth = 接続に使用した認証方法です。
ui-tip-col-uptime = 前回の起動からの経過時間です。
ui-tip-col-mode = Unix の権限ビット。例：rwxr-xr-x（所有者、グループ、その他）。
ui-tip-col-owner = ファイル所有者のユーザー名または数値 ID です。
ui-tip-col-pid = プロセス ID（PID）です。
ui-tip-col-threads = プロセス内のスレッド数です。
ui-tip-col-state = 実行中、スリープ、ディスク待ち、ゾンビなどの状態です。
ui-tip-col-command = プロセスを起動したコマンドの記録です。長い場合は省略されることがあります。
ui-tip-jail-attempts = 監視期間内にブロックを発動する失敗回数です。
ui-tip-jail-window = 失敗回数を集計する期間です。
ui-tip-jail-duration = アドレスのブロックを維持する時間です。
ui-tip-jail-source = SSH やサイトなど、ルールを発動するログの提供元です。
ui-tip-fw-listener = 現在このポートで待ち受けているプロセスです。
ui-tip-fw-current = 現在の SSH 接続を許可するルールです。削除すると接続できなくなる場合があります。
ui-tip-fw-raw = ファイアウォールのルール原文です。読み取り専用です。
ui-tip-stat-slow = リクエストが5件以上のパスを平均所要時間の長い順に表示します。
ui-tip-fw-allow = 一致する接続を許可します。
ui-tip-fw-deny = 応答せずに遮断します。相手側ではタイムアウトになります。
ui-tip-fw-reject = 拒否応答を返して遮断し、相手側では直ちに失敗します。
ui-tip-fw-limit = 送信元ごとに新規接続の頻度を制限し、超過分を拒否します。
ui-tip-fw-drop = 応答せずパケットを破棄します。
ui-tip-fw-direction = 受信はこのホストへの接続、送信はこのホストからの接続です。
ui-tip-fw-zone = ゾーンは firewalld のルール群です。個別指定のないインターフェイスには既定ゾーンが適用されます。
ui-tip-fw-policy = どのルールにも一致しない場合の動作です。
ui-tip-fw-nat = 外部ポートへの通信をこのホストまたは別のホストに転送します。SSH ポート転送とは独立しています。
ui-tip-fw-external = クライアントが接続するポートです。
ui-tip-jail-recidive = 繰り返し違反するアドレスは長期間ブロックします（fail2ban recidive）。
ui-tip-jail-manual = ログではなく手動で追加したブロックです。
ui-tip-jail-allow = 許可リストのアドレスは fail2ban にブロックされません。
ui-tip-root-keys = root のパスワードとキーボード対話式ログインを無効にします。鍵ではログインできます。
ui-tip-kbd = PAM や第2要素でよく使われる対話式認証です。
ui-tip-sshd-match = Match ブロックはユーザーや送信元アドレスごとに既定値を上書きします。
ui-tip-issue-http = ポート80で検証ファイルを提供し自動更新に対応します。ワイルドカードは使えません。
ui-tip-issue-dns = DNS の TXT レコードで検証します。ワイルドカードにも対応します。
ui-tip-issue-platform = 手動検証では毎回新しいレコードが必要です。Cloudflare では追加と更新を自動化できます。
ui-tip-issue-staging = Let's Encrypt のテスト環境を使います。テスト証明書は信頼されず、本番の上限には加算されません。
ui-tip-cert-test = 証明書を置換せずに Certbot で更新をテストします。
ui-tip-cert-force = 更新時期を待たずに更新します。発行上限に加算されます。
ui-tip-cert-issuer = 証明書を発行した認証局（CA）です。
ui-tip-site-proxy = このホストのアプリなどのバックエンドに要求を転送します。
ui-tip-site-static = サイトディレクトリから直接ファイルを配信します。
ui-tip-site-redirect = 訪問者を別の URL にリダイレクトします。
ui-tip-redirect-301 = 恒久的な移転用です。ブラウザや検索エンジンが転送をキャッシュできます。
ui-tip-redirect-302 = 元の URL を維持する一時的な移転用です。
ui-tip-redirect-keep = 元のパスとクエリ文字列を引き継ぎます。
ui-tip-real-ip = 信頼するプロキシの X-Forwarded-For または Cloudflare の CF-Connecting-IP から訪問者の IP を取得します。
ui-tip-origin-direct = 要求は nginx に直接届き、クライアントのアドレスが訪問者のアドレスです。
ui-tip-mcp = Claude Code などの AI ツールがローカル MCP 経由で Rokan を呼び出せます。
ui-tip-cli = rokan コマンド用のローカルサービスです。認証に ROKAN_KEY を使います。
ui-tip-ai-key = 許可範囲が限定されたローカル AI ツール用の認証情報です。
ui-tip-ai-scope = このキーでアクセスできるホストです。選択したグループに追加したホストも含みます。
ui-tip-key-paused = デバイス ID が異なると復元したキーは一時停止されます。有効化前に権限を確認してください。
ui-tip-call-unknown = コマンドを送信しましたが応答がありません。実行済み、または実行中の可能性があります。
ui-tip-call-denied = キーの権限または許可範囲外の呼び出しです。
ui-tip-secrets = Cloudflare トークンなどの認証情報を保存し、許可したコマンドに環境変数として渡します。
ui-tip-option-meta = vim や emacs などで Option の組み合わせに Esc を前置します。
    .windows = vim や emacs などで Alt の組み合わせに Esc を前置します。
    .linux = vim や emacs などで Alt の組み合わせに Esc を前置します。
ui-tip-recovery = パスワードを忘れた場合やデバイス変更時にマスターキーを復旧する24語です。
ui-tip-known-hosts = 指紋を確認済みのホストです。変更時に警告します。
ui-tip-col-fingerprint = 本人確認に使う公開鍵の SHA256 ダイジェストです。
ui-tip-limit = CPU とメモリは60秒間しきい値を超えると警告します。ディスクは毎回確認します。0 で無効です。
ui-tip-swap = 物理メモリが不足するとスワップにメモリページを退避します。
ui-tip-load = 1、5、15分の平均負荷です。CPU コア数と比較してください。
ui-tip-files-follow = ファイルパネルがターミナルの現在のディレクトリに追従します。
ui-tip-journal = サービスとシステムのメッセージをまとめた systemd のログです。
ui-tip-unit-static = 静的ユニットは自動起動を直接有効にできません。通常は別のユニットが起動します。
ui-tip-dangling = リポジトリ名やタグのないイメージです。コンテナが使用中の場合があります。
ui-tip-compose-down = プロジェクトのコンテナとネットワークを停止して削除します。ボリュームは残ります。
ui-tip-compose-rebuild = Compose 設定からイメージをビルドし、必要に応じてコンテナを再作成して起動します。
ui-tip-image-update = このタグの最新イメージを取得します。実行中のコンテナは変わりません。
ui-tip-container-forward = SSH 経由でコンテナのポートをローカルポートに割り当てます。
ui-tip-anonymous-volume = コンテナとともに名前を指定せずに作成したボリュームです。
ui-tip-health = コンテナ自身の検査です。失敗はサービスの異常を示します。
ui-tip-container-enter = コンテナ内でターミナルを開きます（docker exec）。
ui-tip-bench-ratio = マルチコアスコアをシングルコアスコアで割った値です。コア数に近いほど並列効率が高くなります。
ui-tip-host-terminal = このホストに接続してターミナルセッションを開きます。
ui-tip-host-files = このホストのファイルを閲覧・転送します。
ui-tip-host-forward = このホストのポート転送を作成します。
ui-tip-key-unused = この鍵を参照するホストはありません。
ui-tip-key-pending = 有効な検証済み配布は残っていません。
ui-tip-key-deployed = 少なくとも1台のホストに未失効の検証済み配布があります。
ui-tip-key-weak = すべての DSA 鍵と3072ビット未満の RSA 鍵はポリシーで禁止されています。新しい鍵を生成してください。
ui-tip-command-bar = ターミナルの下でコマンドを編集し、Return で送信します。
    .windows = ターミナルの下でコマンドを編集し、Enter で送信します。
    .linux = ターミナルの下でコマンドを編集し、Enter で送信します。
ui-tip-end-session = ホスト上で保持中のセッションを終了し、実行中のプログラムを停止します。
ui-tip-duplicate-session = 同じ接続を新しいタブで開きます。
ui-tip-forward-listen = 接続を受け付けるアドレスです。
ui-tip-forward-target = 通信の転送先アドレスです。
ui-tip-stat-pv = 判別済みクローラーを除く、ステータス400未満のページ要求数です。
ui-tip-stat-uv = 判別済みクローラーを除く、IP と User-Agent の一意な組み合わせの推定数です。
ui-tip-stat-ips = 判別済みクローラーを除く、一意な送信元 IP の推定数です。
ui-tip-level-alert = CPU とメモリはしきい値超過が60秒続くと警告し、しきい値以下が60秒続くと解除します。ディスクは毎回判定します。
ui-tip-proc-end = TERM を送信し正常終了を要求します。
ui-tip-proc-kill = KILL を送信し後処理せず直ちに停止します。
ui-tip-bar-high = 使用率は75%以上で警告しきい値未満です。
ui-tip-bar-alert = 現在の使用率は警告しきい値に達しています。

ui-import-source-finalshell = FinalShell
ui-import-source-json = JSON

ui-local-shell = ローカルシェル
ui-local-shell-hint = 自動：PowerShell 7 がインストールされている場合は pwsh、それ以外は Windows PowerShell を使用
ui-local-shell-auto = 自動
ui-local-shell-powershell = Windows PowerShell
ui-local-shell-cmd = コマンド プロンプト
ui-local-shell-wsl = WSL

ui-container-duration-second = { $n }秒
ui-container-duration-minute = { $n }分
ui-container-duration-hour = { $n }時間
ui-container-duration-day = { $n }日
ui-container-duration-week = { $n }週間
ui-container-duration-month = { $n }か月
ui-container-duration-year = { $n }年

plugin-confirm-title-install = { $name } をインストール
plugin-confirm-title-reinstall = { $name } を再インストール
plugin-confirm-title-update = { $name } を更新
plugin-confirm-install = インストール
plugin-confirm-reinstall = 再インストール
plugin-confirm-update = 更新
plugin-confirm-counting = { $action }（{ $seconds }）
plugin-confirm-wait = { $seconds } 秒後に確認できます
plugin-confirm-no-scripts = スクリプトは含まれていません
plugin-confirm-version = バージョン
plugin-confirm-author = 作者
plugin-confirm-source = 提供元
plugin-confirm-file = ファイル
plugin-confirm-official = 公式
plugin-confirm-local = ローカルファイル
plugin-confirm-warn-local = ローカルファイルからのインストール。Rokan による審査は受けておらず、リスクは自己負担となります
plugin-confirm-warn-local-detail = 作者、権限、説明はすべてプラグイン自身の申告です。Rokan は確認していません。
plugin-confirm-warn-root = root として実行されるスクリプトが含まれています
plugin-confirm-warn-root-detail = スクリプトは選択したホスト上で実行され、Rokan はその動作を制限しません。
plugin-confirm-will-install = このプラグインが行うこと
plugin-confirm-will-update = この更新で行われること
plugin-confirm-packages = システムパッケージをインストール
plugin-confirm-services = サービスを有効化して起動
plugin-confirm-network = ネットワークからダウンロード
plugin-confirm-docker = Docker を使用
plugin-confirm-system-files = システムの設定ファイルを変更
plugin-confirm-users = システムユーザーを作成
plugin-confirm-scheduled = 定期タスクを追加
plugin-confirm-declared = プラグインによる申告
plugin-confirm-files-title = { $name } { $version } のファイル
plugin-confirm-files-footer = 読み取り専用。内容は、これからアップロードして実行するファイルと同じです。
plugin-confirm-files-compared = { $version } と比較、変更 { $n }
plugin-confirm-files-unknown = 比較不可 { $n }
plugin-confirm-files-gone = 削除 { $n }
plugin-confirm-files-differ = パッケージの内容に変更がありますが、ファイルごとの比較はできません
plugin-confirm-role-server = ホスト上で root として実行：インストール、更新、アンインストール、ページデータの読み取り、操作の実行
plugin-confirm-role-module = スクリプトから読み込まれると、ホスト上で root として実行
plugin-confirm-role-ui = このコンピューター上で実行。ネットワーク、ファイル、認証情報にはアクセス不可。このバージョンでは未使用
plugin-confirm-role-ui-loaded = このコンピューターで実行され、ネットワーク、ファイル、認証情報にはアクセスできません（このバージョンでは使用しません）。スクリプトが読み込むと、ホスト上で root として実行されます
plugin-confirm-role-manifest = マニフェスト：システムパッケージ、サービス、ポート、ページ
plugin-confirm-role-icon = アイコン
plugin-confirm-role-other = その他のファイル。スクリプトから読み取りや実行が可能
plugin-confirm-file-new = 追加
plugin-confirm-file-changed = 変更あり
plugin-confirm-file-same = 変更なし
plugin-confirm-file-unknown = 比較不可
plugin-confirm-binary = テキストファイルではありません。サイズ { $size }、SHA-256 { $sha256 }
plugin-confirm-ports-unread = ファイアウォールの状態を取得していません。ポートはインストール後にプラグインのページで許可できます。
plugin-confirm-ports-none = このホストには Rokan で管理できるファイアウォールがありません。
plugin-confirm-ports-off = ファイアウォールが無効のため、許可の必要はありません。
plugin-confirm-ports-read-only = 現在、ファイアウォールルールを変更できません。ポートはインストール後にプラグインのページで許可できます。
plugin-confirm-port-open = 許可済み
plugin-confirm-port-limited = { $source } に許可済み
plugin-confirm-install-on = { $n } 台のホストにインストール
plugin-confirm-update-on = { $n } 台のホストを更新
plugin-confirm-repository = パッケージソースを追加
plugin-confirm-repository-key = 署名鍵はプラグインに付属
plugin-confirm-new-key = ソースの鍵を交換
plugin-confirm-new-key-hosts = 公式ソースを追加したホスト
plugin-confirm-theme = 配色を追加
plugin-confirm-command = クイックコマンドを追加
plugin-confirm-script = スクリプトを実行
plugin-confirm-role-key = パッケージソースの公開鍵
plugin-confirm-role-theme = 配色
plugin-confirm-files-offered = 読み取り専用。内容は Rokan が提供するパッケージと同じです。

plugin-list-checking = 確認中
plugin-list-not-installed = 未インストール
plugin-list-installed = インストール済み
plugin-list-available = { $version } に更新可能
plugin-list-unsupported = このホストは非対応
plugin-list-needs-managers = { $managers } が必要
plugin-list-needs-docker = Docker と Docker Compose が必要
plugin-list-needs-systemd = systemd が必要
plugin-list-or-two = { $a } または { $b }
plugin-list-or-three = { $a }、{ $b }、または { $c }
plugin-list-installing = インストール中
plugin-list-updating = { $version } に更新中
plugin-list-uninstalling = アンインストール中
plugin-list-install-failed = インストール失敗
plugin-list-update-failed = 更新失敗
plugin-list-uninstall-failed = アンインストール失敗
plugin-list-still-using = { $version } を引き続き使用中
plugin-list-damaged = 破損
plugin-list-damaged-note = インストール記録を読み取れません
plugin-list-newer-rokan = 新しいバージョンの Rokan が必要
plugin-list-version = プラグインのバージョン { $version }
plugin-list-version-unknown = プラグインのバージョン不明
plugin-list-files = プラグインのファイルを表示
plugin-list-uninstall = アンインストール
plugin-list-force-remove = 強制的に除去
plugin-choice-official = { $version } · 公式ソース
plugin-choice-system = システム標準
plugin-list-update = 更新あり
plugin-error-step-prepare = 準備
plugin-error-step-repository = パッケージソースを追加
plugin-error-step-packages = システムパッケージをインストール
plugin-error-step-packages-check = システムパッケージを確認
plugin-error-step-install = インストールスクリプトを実行
plugin-error-step-services = サービスを起動
plugin-error-step-update = 更新スクリプトを実行
plugin-error-step-switch = バージョンを切り替え
plugin-error-step-stop = サービスを停止
plugin-error-step-uninstall = アンインストールスクリプトを実行
plugin-error-step-remove-packages = システムパッケージを削除
plugin-error-step-remove = プラグインを削除
plugin-error-step-action = 操作を実行
plugin-error-failed =
    { $task ->
        [install] インストールに失敗しました：{ $reason }
        [update] { $version } への更新に失敗しました：{ $reason }
        [uninstall] アンインストールに失敗しました：{ $reason }
       *[action] 操作に失敗しました：{ $reason }
    }
plugin-error-see-output =
    { $task ->
        [install] インストールに失敗しました。出力を確認してください。
        [update] { $version } への更新に失敗しました。出力を確認してください。
        [uninstall] アンインストールに失敗しました。出力を確認してください。
       *[action] 操作に失敗しました。出力を確認してください。
    }
plugin-error-cancelled =
    { $task ->
        [install] インストールをキャンセルしました。
        [update] 更新をキャンセルしました。
        [uninstall] アンインストールをキャンセルしました。
       *[action] 操作をキャンセルしました。
    }
plugin-error-interrupted =
    { $task ->
        [install] インストールが中断されました。
        [update] { $version } への更新に失敗しました：処理が中断されました。
        [uninstall] アンインストールが中断されました。
       *[action] 操作が中断されました。
    }
plugin-error-interrupted-detail = エージェントが停止または再起動しました。
plugin-error-retry-from = 再試行すると「{ $step }」から続行します。
plugin-error-cancelled-detail = 「{ $step }」で停止しました。インストール済みのシステムパッケージはホストに残っています。
plugin-error-update-detail = 「{ $step }」で停止しました。{ $version } は引き続き使用できますが、システムは新旧バージョンの中間の状態にある可能性があります。
plugin-error-uninstall-detail = プラグインのページのデータと操作は利用できなくなりました。再試行ではアンインストール時の選択がそのまま使われます。
plugin-error-upgrade = 先にシステム全体のアップグレードが必要です。
plugin-error-upgrade-detail = このホストにはアップグレード待ちのパッケージがあり、pacman は一部だけのアップグレードに対応していません。
plugin-error-start = { $unit } を起動できません。
plugin-error-stop = { $unit } を停止できません。
plugin-error-script-failed = スクリプトがエラーを報告しました。
plugin-error-script-faulty = プラグインのスクリプトでエラーが発生しました。
plugin-error-script-author = 出力をプラグインの作者に送ってください。
plugin-error-timeout = スクリプトの実行が 30 分を超えたため終了しました。
plugin-error-timeout-short = スクリプトの実行が 30 秒を超えたため終了しました。
plugin-error-stopped = キャンセルされたか、エージェントが停止しました。
plugin-error-system = ホスト上で操作に失敗しました。
plugin-error-source = 公式ソースを使用できませんでした。出力を確認してください。
plugin-error-official = プラグイン ID「{ $id }」は公式プラグインのものです。ローカルファイルで公式プラグインを置き換えることはできません。
plugin-error-older = { $name } { $installed } がインストール済みで、このファイルのバージョンは { $version } です。より低いバージョンはインストールできません。
plugin-error-package = このファイルは有効なプラグインパッケージではありません。
plugin-error-needs-managers = このプラグインには { $managers } が必要です。
plugin-error-needs-docker = Docker と Docker Compose のインストールが必要です。
plugin-error-needs-agent = このプラグインにはエージェント { $version } 以降が必要です。Rokan を更新すると、ホストのエージェントも更新されます。
plugin-error-needs-systemd = このプラグインには systemd が必要です。
plugin-error-refused-release = 公式ソースには、このホストのシステム向けのこのバージョンがありません。
plugin-error-refused-installed = { $name } { $version } がインストール済みで、選択したバージョンと一致しません。
plugin-error-refused-repository = { $path } でこのパッケージソースが設定済みです。
plugin-error-refused-kept = { $path } は以前のインストールで残されたものです。そのときのバージョンを選択してください。
plugin-error-scripts = このプラグインにはスクリプトが含まれていますが、root としての実行が確認されていません。
plugin-error-state =
    { $state ->
        [installing] { $name } は他のデバイスからインストール中です。更新して再試行してください。
        [updating] { $name } は他のデバイスから更新中です。更新して再試行してください。
        [uninstalling] { $name } は他のデバイスからアンインストール中です。更新して再試行してください。
        [install_failed] { $name } はインストールに失敗しているため、この操作はできません。更新して再試行してください。
        [update_failed] { $name } は更新に失敗しているため、この操作はできません。更新して再試行してください。
        [uninstall_failed] { $name } はアンインストールに失敗しているため、この操作はできません。更新して再試行してください。
        [damaged] { $name } のインストール記録が破損しているため、この操作はできません。更新して再試行してください。
       *[installed] { $name } はインストール済みです。更新して再試行してください。
    }

plugin-page-started = 起動済み
plugin-page-oneshot = 常駐プロセスなし
plugin-page-not-found = 見つかりません
plugin-page-names-unread = 一部の項目を読み取れません。
plugin-page-names-invalid = 名前が無効な項目や重複する項目は表示されていません。
plugin-page-truncated = 結果は切り詰められています：最大 { $rows } 行、各値は最大 { $bytes } バイトです。
plugin-page-row-chars = 名前に対応していない文字が含まれるため、ここでは操作できません
plugin-page-row-name = 名前がない、長すぎる、または重複しているため、ここでは操作できません
plugin-page-port-closed = 未許可
plugin-page-port-unknown = 判定できません
plugin-page-port-off = ファイアウォールは無効
plugin-page-port-none = Rokan で管理できるファイアウォールなし
plugin-page-open = 許可
plugin-page-open-port = { $port } を許可
plugin-page-rules-locked = 現在、ファイアウォールルールを変更できません。
plugin-page-unread = 先に現在のデータを読み取る必要があります。
plugin-page-log-unavailable = ログで表示できるのは、/var/log とその直下のフォルダにある非圧縮ファイルのみです。
plugin-page-row-title = { $action }「{ $row }」
plugin-page-row-question = { $action }「{ $row }」？
plugin-page-rule-chars = 使用できる文字は { $chars } のみです
plugin-page-rule-and = { $a }、{ $b }
plugin-page-rule-space = スペース
plugin-page-rule-min = { $n } 文字以上
plugin-page-rule-max = { $n } 文字以内
plugin-page-rule-length = { $min }～{ $max } 文字
plugin-page-rule-optional = 空欄可
plugin-page-rule-empty = 入力が必要です
plugin-page-rule-control = 制御文字は使用できません
plugin-page-rule-number = { $min }～{ $max } の整数
plugin-page-rule-choice = 1 つ選択してください
plugin-task-running =
    { $task ->
        [install] { $name } をインストール中…
        [update] { $name } を更新中…
        [uninstall] { $name } をアンインストール中…
       *[action] 「{ $name }」を実行中…
    }
plugin-task-done =
    { $task ->
        [install] { $name } をインストールしました。
        [update] { $name } を { $version } に更新しました。
        [uninstall] { $name } をアンインストールしました。
       *[action] 「{ $name }」が完了しました。
    }
plugin-task-leave =
    { $task ->
        [install] このページを離れても、接続を切断しても、インストールはホストで続行されます。
        [update] このページを離れても、接続を切断しても、更新はホストで続行されます。
        [uninstall] このページを離れても、接続を切断しても、アンインストールはホストで続行されます。
       *[action] このページを離れても、接続を切断しても、操作はホストで続行されます。
    }
plugin-task-leave-closed = { $leave }{ $reason }。
plugin-task-closed-packages = パッケージマネージャーの実行中はキャンセルできません
plugin-task-closed-switch = バージョンの切り替え中はキャンセルできません
plugin-task-closed-remove = プラグインの削除中はキャンセルできません
plugin-task-cancelling = キャンセル中
plugin-task-lost = タスクの出力が中断されました。
plugin-task-lost-detail = タスクはホストでまだ実行中の可能性があります。更新すると再度読み取れます。
plugin-task-steps = 手順
plugin-task-steps-retry = 再試行で実行される手順
plugin-task-remove-data = プラグインのデータも削除
plugin-task-busy = { $name } のプラグインタスクを実行中です
plugin-task-cancel = プラグインタスクをキャンセル
plugin-task-label-install = プラグインをインストール
plugin-task-label-update = プラグインを更新
plugin-task-label-uninstall = プラグインをアンインストール
plugin-task-label-action = プラグインの操作を実行
plugin-refused = エージェントがこのプラグイン操作を拒否しました
plugin-list-from-file = ファイルからインストール
plugin-notice-damaged = { $name } のインストール記録が破損しています
plugin-notice-damaged-detail = ホスト上のこのプラグインの状態またはファイルを読み取れないため、使用、再試行、更新ができません。プラグインの登録を削除すると再インストールできます。{ $name } とそのデータには影響しません。
plugin-notice-newer = { $name } には新しいバージョンの Rokan が必要です
plugin-notice-newer-detail = このプラグインは新しいバージョンの Rokan でインストールされたため、このバージョンでは読み取れません。Rokan を更新すると引き続き使用できます。アンインストールすることもできます。
plugin-confirm-files-installed = 読み取り専用。内容はホストにインストール済みのバージョンと同じです。
plugin-uninstall-title = { $name } をアンインストールしますか？
plugin-uninstall-message = このプラグインとそのページを「{ $host }」から除去します。以下の項目は、選択した場合にのみ実行されます。
plugin-uninstall-services = サービスを停止して無効化
plugin-uninstall-services-detail = { $units }。これらのサービスを使用するアプリは接続できなくなります。
plugin-uninstall-packages = システムパッケージを削除
plugin-uninstall-packages-detail = { $packages }。同時にインストールされたほかのパッケージと設定ファイルは残ります。
plugin-uninstall-data = プラグインのデータを削除
plugin-uninstall-data-detail = プラグインがエージェントのデータディレクトリに保存したファイル。削除後は復元できません。
plugin-uninstall-with-data = アンインストールしてデータを削除
plugin-force-title = { $name } を強制的に除去しますか？
plugin-force-message = プラグインの登録とそのページのみを除去します。アンインストールスクリプトの実行、サービスの停止、システムパッケージの削除は行いません。プラグインがインストールした内容はホストに残る場合があり、以後 Rokan では管理されません。
plugin-force-with-data = 強制的に除去してデータを削除
plugin-dialog-file = このファイルはインストールできません
plugin-dialog-unreadable = 選択したファイルを読み取れません。
plugin-dialog-unsupported = このホストは { $name } に対応していません
plugin-dialog-busy-detail = 現在の操作が完了してから再試行してください。変更は行われていません。
plugin-dialog-changed = プラグインの状態が変更されました
plugin-dialog-changed-detail = { $name } は別のデバイスで変更されました。更新してから再試行してください。
plugin-dialog-failed =
    { $task ->
        [install] { $name } をインストールできません
        [update] { $name } を更新できません
       *[uninstall] { $name } をアンインストールできません
    }
plugin-dialog-upload = プラグインパッケージを「{ $host }」にアップロードできませんでした。変更は行われていません。

agent-uninstall-plugins = { $names } のソフトウェアは残ります。Rokan による管理は終了し、Rokan ディレクトリ内のプラグインデータは削除されます。
agent-uninstall-plugins-unknown = プラグイン一覧を読み取れません。インストール済みのソフトウェアは残りますが、管理は終了し、Rokan ディレクトリ内のプラグインデータは削除されます。

plugin-confirm-id = プラグイン ID
plugin-confirm-replaces = インストール済みの「{ $name }」（{ $author }）を置き換えます
plugin-confirm-new-services = 追加されるサービス

plugin-page-gone = プラグインまたは行が変更されたため、フォームを閉じました。
plugin-page-unknown = 結果は不明です。再試行の前に現在の状態を確認してください。
plugin-port-moved = 現在の使用ポートは { $current } のため、{ $port } は開放しませんでした。
plugin-port-stopped = 自動開放を停止しました。ファイアウォールで次のポートを確認してください：{ $ports }。
plugin-port-note = 変更はファイアウォールのみが対象です。プラグインには影響しません。
plugin-home-host = ホスト
plugin-home-local = このコンピュータ
plugin-home-hosts = ホスト { $n } 台
plugin-home-progress = { $task } · { $done } / { $total } 台
plugin-home-failed = { $n } 台で失敗
plugin-home-updating = 更新中
plugin-home-removing = 削除中
plugin-home-uploading = パッケージをアップロード中
plugin-home-install-on = ホストにインストール
plugin-home-offline = ほか { $n } 台のホストは未接続のため表示されません
plugin-home-unread = { $names } のプラグインを読み取れないため、表示されません
plugin-home-when-official = 公式ソースを選択した場合
plugin-home-services = サービスを管理
plugin-home-ports = ポートを使用
plugin-home-root = root でスクリプトを実行
plugin-home-here = このコンピュータで
plugin-home-run-code = コードの実行
plugin-home-use-network = ネットワークへのアクセス
plugin-home-yes = あり
plugin-home-no = なし
plugin-home-supports = 対応
plugin-home-checked = プラグインカタログの確認：{ $time }
plugin-home-check-failed = プラグインカタログを更新できませんでした。
plugin-home-check-shown = { $time } 時点のカタログを表示しています。
plugin-home-check-embedded = Rokan に付属するプラグインを表示しています。
plugin-home-empty = プラグインはありません
plugin-home-no-match = 一致するプラグインはありません
plugin-target-install = インストール先
plugin-target-update = 更新
plugin-target-count = { $n } 台を選択
plugin-target-offline = 未接続
plugin-target-no-agent = エージェント未インストール
plugin-target-old-agent = エージェントの更新が必要
plugin-target-busy = 処理中
plugin-target-unread = 読み取り不可
plugin-target-no-source = 公式ソースなし
plugin-target-no-version = 公式ソースに { $version } なし
plugin-target-has = { $name } { $version } あり
plugin-target-repository = このパッケージソースあり
plugin-target-keep = { $version } を選択してください
plugin-target-keep-any = 以前のバージョンを選択してください
plugin-version-label = { $name } のバージョン
plugin-version-hint = インストール後にメジャーバージョンは変更できません。マイナーバージョンはシステムとともに更新されます。
plugin-remove = 削除
plugin-remove-title = { $name } を削除しますか？
plugin-remove-message = 「外観」でこのプラグインの { $theme } を使用しています。削除後は既定の配色に切り替わります。

plugin-view-section = プラグイン
plugin-view-more = その他の操作
plugin-view-name = 名前
plugin-view-summary = 概要
plugin-view-source = 提供元
plugin-view-version = プラグインのバージョン
plugin-view-status = 状態
plugin-view-services = サービス
plugin-view-unit = ユニット
plugin-view-description = 説明
plugin-view-ports = ポート
plugin-view-use = 用途
plugin-view-current = 使用中
plugin-view-firewall = ファイアウォール
plugin-view-in-firewall = ファイアウォールで表示
plugin-view-logs = ログ
plugin-view-in-logs = ログで表示
plugin-view-read-at = { $time } に取得
plugin-view-reading = 読み取り中…
plugin-view-unreadable = 読み取れません。
plugin-view-empty = 項目なし
plugin-view-choose = 未選択
plugin-view-refused = ホストはこの操作を完了しませんでした：
plugin-view-output = 出力
plugin-view-output-hide = 出力を隠す
plugin-view-files = ファイル
plugin-view-file = 表示
plugin-view-open-port = インストール後にファイアウォールで許可
plugin-view-ready = 確定できます
plugin-view-start = 起動
plugin-view-stop = 停止…
plugin-view-restart = 再起動…

ui-route-open = 経路テスト…
ui-route-title = 経路テスト
ui-route-start = 始点
ui-route-end = 終点
ui-route-method = 方式
ui-route-swap = 始点と終点を入れ替え
ui-route-type-address = アドレスを入力…
ui-route-address-placeholder = IP アドレスまたはドメイン名
ui-route-use-tcp = TCP に切り替え
ui-route-update-agent = エージェントを更新
ui-route-download = ダウンロード
ui-route-restart = もう一度実行
route-out = 往路
route-back = 復路
route-column-hop = ホップ
route-column-address = アドレス
route-column-loss = ロス
route-column-average = 平均 ms
route-column-min = 最小 ms
route-column-max = 最大 ms
route-column-jitter = ジッター ms
route-no-answer = 応答なし
route-answers = { $address }　応答 { $n }
route-running = 実行中 · { $time }
route-stopped = 停止 · { $time }
route-hops = ホップ数 { $n }
route-loss = ロス { $loss }%
route-port-closed = ポートは閉じています
route-end-silent = 終点の応答なし
route-end-missed = 終点に未到達
route-busy = ホストはほかのテストを実行中です
route-lost = { $host } は切断されました
route-lost-kept = { $host } は切断されました · 切断前の結果を表示
route-fault-resolve = { $target } を解決できません
route-fault-address = { $target } は単一ホストのアドレスではありません
route-fault-network = { $target } に送信できません。ネットワークがないか、このアドレスへの経路がありません
route-fault-denied = システムが ICMP のテストを許可していません
route-fault-denied-icmp = システムが ICMP のテストを許可していません。TCP をお試しください
route-fault-denied-tcp = システムが TCP のテストを許可していません。ICMP をお試しください
route-same = 始点と終点が同じため、テストできません
route-not-host = 終点が接続中のホストではないため、復路はテストできません
route-no-address = このコンピューターのグローバルアドレスが不明なため、テストできません
route-back-offline = { $host } に接続すると復路をテストできます
route-offline = { $host } は未接続です
route-needs-agent = { $host } にエージェントがありません
route-needs-update = { $host } のエージェントは更新が必要です
route-agent-pending = { $host } のエージェントは準備中です
route-unsupported = { $host } はエージェントに対応していません
route-missing = ホストからの経路テストはエージェントが実行します。始点がこのコンピューターの場合は不要です。
route-hint-placeholder = ドメイン名がプロキシソフトの仮アドレス { $address } に解決されました。以下は実際の経路ではありません。
route-hint-intercepted = ローカルネットワークのプロキシがこのアドレスへの接続を代行しています。以下は実際の経路ではありません。
route-hint-jump-start = このホストには踏み台ホスト { $host } 経由で接続するため、始点をその踏み台に設定しました。
route-hint-jump-direct = このホストには踏み台ホスト { $host } 経由で接続します。以下はこのコンピューターからの直接の経路で、実際の接続経路ではありません。
route-hint-bench = { $host } でベンチマークを実行中です。遅延とロスが高めになります。
route-hint-bench-local = このコンピューターでベンチマークを実行中です。遅延とロスが高めになります。
route-hint-proxy = このホストにはプロキシ経由で接続します。以下はプロキシを通らない経路です。
route-hint-end-jump =
    { $side ->
        [back] 復路の終点は踏み台ホスト { $host } のアドレスで、このコンピューターではありません。
       *[out] 終点は踏み台ホスト { $host } のアドレスで、このコンピューターではありません。
    }
route-hint-end-proxy =
    { $side ->
        [back] 復路の終点はプロキシのアドレスで、このコンピューターではありません。
       *[out] 終点はプロキシのアドレスで、このコンピューターではありません。
    }
route-hint-silent = 終点が ICMP に応答しません。ホストが ping を禁止している可能性があります。
route-hint-loss = ロスはホップ { $hop } から始まり、終点まで続いています。
route-hint-far = ホップ { $hop } までテストしましたが、終点に到達していません。
route-hint-cut = ホップ { $hop } より先の応答がありません。経路がここで途切れているか、その先のルーターとホストが応答していません。
route-hint-cut-all = 途中の応答がまったくありません。経路が始点の近くで途切れているか、ルーターとホストが応答していません。
route-hint-blocked = ホップ { $hop } が終点に到達できないと報告しました。経路はここで途切れています。
route-hint-limited = ホップ { $hop } にロスがありますが、終点にはありません。通常はルーターが応答を制限しているだけで、接続に影響はありません。
route-copy-note = このコンピューターのグローバルアドレスを含む可能性があります
route-column-network = ネットワーク
route-network-lan = ローカルネットワーク
route-network-carrier = 通信事業者の内部網
route-networks-missing = ネットワーク名データは未ダウンロード · 5.3 MB、提供 DB-IP
route-networks-downloading = ネットワーク名データをダウンロード中 · { $percent }%
route-networks-unreachable = ネットワーク名データをダウンロードできません。download.db-ip.com に接続できません
route-networks-unusable = ネットワーク名データをダウンロードできません。ファイルを使用できません
route-networks-unsaved = ネットワーク名データをダウンロードできません。ファイルを保存できません
route-networks-ready = ネットワーク名データ提供 DB-IP · { $year }年{ $month }月

latency-empty = このホストのエージェントが、ターゲットまでの遅延、ジッター、ロスを継続的に測定します。
latency-needs-agent = 遅延の監視はエージェントが行います。
latency-needs-update = エージェントのバージョンが古く、遅延の監視に対応していません。
latency-add = ターゲットを追加…
latency-full = ターゲット数が上限（{ $max }）に達しました
latency-target = ターゲット
latency-last-hour = 直近 1 時間
latency-loss = ロス
latency-delay = 遅延
latency-range-hour = 1 時間
latency-range-day = 24 時間
latency-range-week = 7 日
latency-range-quarter = 90 日
latency-average = 平均
latency-min = 最小
latency-max = 最大
latency-jitter = ジッター
latency-moved = { $name } のアドレスは { $new } に変更されましたが、{ $old } の監視が続いています。ターゲットを編集して保存すると更新されます。
latency-alert-loss = { $name } から { $target } へのロスが 5 分間 { $limit }% を超えています
latency-alert-delay = { $name } から { $target } への遅延が 5 分間 { $limit } ms を超えています
activity-latency-loss-raised = { $name } から { $target } へのロスが上限を超えました
activity-latency-loss-cleared = { $name } から { $target } へのロスが正常に戻りました
activity-latency-delay-raised = { $name } から { $target } への遅延が上限を超えました
activity-latency-delay-cleared = { $name } から { $target } への遅延が正常に戻りました
latency-form-add = ターゲットを追加
ui-latency-edit = 編集…
latency-form-edit = ターゲットを編集
latency-form-start = 始点 { $name }
latency-form-choose = ホストを選択するかアドレスを入力
latency-form-type = アドレスを入力
latency-form-type-open = アドレスを入力…
latency-form-address = アドレス
latency-form-name = 名前
latency-form-optional = 任意
latency-form-method = 方式
latency-form-port = ポート
latency-form-alerts = アラート
latency-form-loss = ロスが次を超えたら
latency-form-delay = 遅延が次を超えたら
latency-form-note = 5 分間続くとアラートを出します。Rokan が { $name } に接続している間だけ有効です。
latency-form-ssh = ポート { $port } は { $name } の SSH ポートです。プローブのたびに（15 秒ごと）SSH ログに記録が残ります。
latency-form-address-changed = アドレスが変更されました。保存すると履歴は最初からになり、これまでの履歴は削除されます。
latency-form-method-changed = 方式が変更されました。保存すると履歴は最初からになり、これまでの履歴は削除されます。
latency-form-port-changed = ポートが変更されました。保存すると履歴は最初からになり、これまでの履歴は削除されます。
latency-form-invalid-address = 有効な IP アドレスまたはホスト名を入力してください
latency-form-invalid-loss = ロスは 1～100 で指定してください
latency-form-invalid-delay = 遅延を入力してください
latency-form-duplicate = このターゲットはすでに監視しています
latency-conflict = ターゲットが別の場所で変更されたため、この変更は保存されませんでした。
latency-delete-title = ターゲット { $name } を削除しますか？
latency-delete-text = 監視を停止し、このターゲットの履歴をすべて削除します。この操作は取り消せません。
latency-matrix-note = 直近 1 時間の平均遅延 · 行が始点、列が終点
latency-matrix-hidden = 非表示 { $count } · 未接続で監視なし
latency-matrix-start = 始点
latency-matrix-loss = ロス { $value }
latency-matrix-add = 追加
latency-matrix-offline = 未接続のため、このホストを始点とするデータを読み取れません
latency-matrix-no-agent = エージェントが未インストールのため、始点にできません
latency-matrix-empty = 監視はありません。
latency-matrix-empty-hint = セルで 1 つずつ追加するか、リストで複数のホストを選択して相互に監視します。
latency-cell-hour = 直近 1 時間の平均
latency-cell-day = 直近 24 時間
latency-mutual-title = 相互に遅延を監視しますか（ホスト { $count }）？
latency-mutual-summary = 方向 { $all }：追加 { $new } · 既存 { $old }。
latency-mutual-summary-skipped = 方向 { $all }：追加 { $new } · 既存 { $old } · スキップ { $skipped }。
latency-mutual-note = 始点となる各ホストに他のホストのアドレスが保存されます。追加するターゲットは ICMP を使い、ロスが { $limit }% を超えるとアラートを出します。
latency-mutual-new = 追加
latency-mutual-present = 既存
latency-mutual-skipped = スキップ
latency-mutual-failed = 失敗
latency-mutual-no-agent = { $name } にはエージェントが未インストールのため、始点にできません。
latency-mutual-old-agent = { $name } のエージェントはバージョンが古いため、始点にできません。
latency-mutual-offline = { $name } は未接続のため、始点にできません。
latency-mutual-full = { $name } のターゲット数が上限（{ $max }）に達しています。
latency-mutual-failure = { $name }：{ $reason }
latency-mutual-reading = 監視中のターゲットを読み取っています…
latency-mutual-done = ターゲットを追加しました：{ $count }
latency-source-local = このコンピューターからこのホストまで
latency-source-targets = 監視ターゲット
ui-host-action-monitor-latency = 相互に遅延を監視…

tunnel-target-self = このホストのポート
tunnel-target-address = 別のアドレス
tunnel-target-host = 別のホスト
tunnel-label-port = { $name } のポート
tunnel-label-service = { $name } のサービス
tunnel-label-service-unknown = 転送先ホストのサービス
tunnel-label-via = 経路
tunnel-label-transport = トランスポート
tunnel-label-way = 接続の向き
tunnel-no-agent = エージェント未インストール
tunnel-connect-hint = 接続するとサービスを選択できます
tunnel-not-linux = { $host } は Linux ホストではないため、トンネルを使用できません
tunnel-reading = ホストの状態を読み取っています…
tunnel-all-addresses = すべてのアドレス
tunnel-via-tls = TLS 直接接続
tunnel-via-tls-note = エージェントが転送し、パッケージのインストールは不要です。127.0.0.1 のみで待ち受けるサービスにも接続できます。
tunnel-via-wireguard-note = システムのカーネルが転送し、wireguard-tools のインストールが必要です。サービスがすべてのアドレスで待ち受けている必要があります。
tunnel-via-plain = 暗号化なし
tunnel-via-plain-note = トンネルを作らず、転送先ホストのパブリックアドレスへ直接転送します。サービスがそのアドレスで待ち受けている必要があります。
tunnel-plain-refused = 使用できません：{ $reason }
tunnel-plain-bound = { $service } は { $address } のみで待ち受けています。パブリックアドレスで待ち受ける必要があります
tunnel-wireguard-bound = { $service } は { $address } のみで待ち受けています。すべてのアドレスで待ち受ける必要があります
tunnel-wireguard-kernel = { $name } のカーネルは WireGuard に対応していません
tunnel-wireguard-foreign = { $name } のインターフェイス rokan0 は Rokan の管理対象ではありません
tunnel-wireguard-lost = { $name } の WireGuard 鍵がないか、破損しています
tunnel-wireguard-installer = { $name } には wireguard-tools がなく、apt、dnf、pacman もありません
tunnel-wireguard-addresses = 10.86.0.0 から 10.95.255.255 までに使用できるトンネルアドレスがありません
tunnel-wireguard-network = { $name } のネットワーク { $network } にトンネルアドレス { $address } が含まれています
tunnel-plain-ipv6 = ufw は IPv6 アドレスへの転送に対応していません
tunnel-plain-note = 2 台のホスト間の通信が暗号化されるかどうかはサービス自体によります。{ $name } のファイアウォールで { $source } からの { $port } を許可する必要があります。
tunnel-plain-note-any = 2 台のホスト間の通信が暗号化されるかどうかはサービス自体によります。{ $name } のファイアウォールで { $port } を許可する必要があります。
tunnel-installs-both = 2 台のホストに wireguard-tools をインストールします。
tunnel-installs-one = { $name } に wireguard-tools をインストールします。
tunnel-notes = { $first }{ $then }
tunnel-udp-quic = UDP は QUIC のみ対応
tunnel-udp-over-tcp = 2 台のホスト間のトンネルは TCP を使用しており、UDP に対応していません。
tunnel-standing = { $entry } と { $target } の間には既にトンネルがあります。
tunnel-way = { $from } から { $to } へ接続
tunnel-way-auto = 自動：{ $way }
tunnel-no-public = { $name } にはパブリックアドレスがありません
tunnel-behind-jump = { $name } は踏み台ホストまたはプロキシ経由で接続されています
tunnel-unresolved = { $from } は { $name } のアドレスを解決できません
tunnel-same-host = 入口と同じホストです。
tunnel-source-invalid = 有効なアドレスまたはネットワークではありません
tunnel-port-forwarded = 別のポート転送が使用中
tunnel-page-gone = このホストのファイアウォール画面は準備ができていません。更新してからもう一度お試しください。
tunnel-side-entry = { $name } 入口
tunnel-side-target = { $name } 転送先ホスト
tunnel-term-open = 許可するポート
tunnel-term-dial = 接続先
tunnel-term-allow = アクセスを許可
tunnel-term-interface = 追加されるインターフェイス
tunnel-only = { $name } のみ
tunnel-service-note = エージェントが提供し、一般ユーザーとして実行されます
tunnel-source-translated = { $name } の送信元アドレスを特定できないため、送信元を制限できません。他のホストからの接続は拒否されます。
tunnel-source-moving = { $name } のアドレスは固定されていないため、送信元を制限できません。他のホストからの接続は拒否されます。
tunnel-confirm-footer = 適用後に SSH 接続を自動で確認し、接続できない場合は元に戻します
tunnel-step-check = 2 台のホストを確認
tunnel-step-setup = { $name } を設定
tunnel-step-wait = トンネルの接続を待機
tunnel-step-undo = 変更を元に戻す
tunnel-port-open = { $port } は既に許可されています。
tunnel-port-proving = { $port } を許可しました。SSH 接続を確認しています。
tunnel-port-proved = { $port } を許可しました。SSH 接続は正常です。
tunnel-countdown = 残り { $seconds } 秒です。確認できない場合は自動的に元に戻します。
tunnel-service-started = TLS 直接接続サービスを開始しました。
tunnel-installing = { $name } に wireguard-tools をインストールしています。
tunnel-install-failed = wireguard-tools をインストールできませんでした：{ $reason }
tunnel-install-failed-on = { $name } に wireguard-tools をインストールできませんでした：{ $reason }
tunnel-install-other = パッケージマネージャーがエラーを報告しました。
tunnel-slow = { $seconds } 秒待機しましたが、{ $from } は { $to } に接続していません。
tunnel-slow-hint = { $name } のクラウド事業者のセキュリティグループを確認してください。次の許可が必要です。
tunnel-keep-waiting = 待機を続ける
tunnel-cancel = キャンセルして元に戻す
talk-cancelled = キャンセルしました
tunnel-failed = 追加できませんでした。
tunnel-failed-restored = 追加できませんでした。2 台のホストは元の状態に戻りました。
tunnel-reapplied = ポート転送を再適用しました。
tunnel-done = ポート転送を追加しました。
tunnel-left = { $name } を元に戻せませんでした。{ $what } が残っています。
talk-no-connection = { $name } への管理接続を利用できません。
talk-timeout = { $name } での操作がタイムアウトしました。
tunnel-kept-unknown = { $name } の設定が削除されたか確認できませんでした。
tunnel-left-unknown = { $name } が元に戻されたか確認できませんでした。
tunnel-left-used = { $name } には { $what } が残っています。他の設定で使用中です。
tunnel-rule-asleep = { $name } のファイアウォールは停止中です。{ $port } を許可するルールは残っており、ファイアウォールの起動後に再び有効になります。
tunnel-forward-asleep = { $name } のファイアウォールは停止中です。ポート転送 { $port } は残っており、ファイアウォールの起動後に再び有効になります。
tunnel-left-rule = ファイアウォールルール { $port }
tunnel-left-forward = ポート転送 { $port }
tunnel-left-tunnel = { $name } へのトンネル
tunnel-changed = ホストの状態が変更されたため、操作を停止しました。
talk-lost = { $name } との接続が切れ、30 秒以内に復旧しませんでした。
tunnel-reverted = ファイアウォールの変更後、{ $name } への新しい SSH 接続を確立できなかったため、変更を元に戻しました。
talk-busy = { $name } のエージェントは別の変更を実行中です。
tunnel-not-applied = { $name } のトンネル設定を適用できませんでした。
tunnel-relaunch = 2 台のホストのポート転送を変更中です。再起動すると変更が中断されます。
tray-tunnels-count = 変更中のポート転送：{ $n }
tunnel-label-active = 現在の接続
tunnel-label-received = 受信量
tunnel-label-sent = 送信量
tunnel-label-entry = 入口
tunnel-label-exit = 転送先サービス
tunnel-label-incoming = 他のホストから
tunnel-label-last = 最終接続
tunnel-label-tunnel = トンネル
tunnel-label-tunnel-port = トンネルのポート
tunnel-from = { $name } から
tunnel-full = 上限に到達
tunnel-gone = { $name } にはこのホストとのトンネルがありません。
tunnel-gone-forward = { $name } には { $service } へのポート転送がありません。
tunnel-idle = { $name } とのトンネルを使用するポート転送はありません。
tunnel-remains = このホストには TLS 直接接続サービスと { $port } の許可ルールが残っています。
tunnel-remains-service = このホストには TLS 直接接続サービスが残っています。
tunnel-remains-rule = このホストには対応するアクセス許可が残っています。
tunnel-remains-interface = このホストにはインターフェイス rokan0 が残っています。
tunnel-remains-interface-port = このホストにはインターフェイス rokan0 と { $port } の許可ルールが残っています。
tunnel-differs = 両端の設定が一致していません。
tunnel-differs-transport = { $entry } は { $here }、{ $target } は { $there } を使用しています。
tunnel-differs-both = { $entry } と { $target } の両方が相手に接続する設定です。
tunnel-differs-neither = { $entry } と { $target } の両方が相手の接続を待つ設定です。
tunnel-differs-missing = { $entry } は { $here } に転送しますが、{ $target } に対応する設定がありません。
tunnel-differs-service = { $entry } は { $here } に転送し、{ $target } は { $there } を許可しています。
tunnel-differs-forward = { $name } のファイアウォールに { $target } へのポート転送がありません。
tunnel-connecting = トンネルに接続中です。
tunnel-dropped = トンネルは { $time } に切断され、再接続中です。
tunnel-dropped-note = 復旧するまで、このポートへの新しい接続は失敗します。
tunnel-unreachable = 転送先ホストに接続できません。
tunnel-unreachable-in = { $time } 以降、{ $name } からの接続がありません。ホストがオンラインで、{ $to } の { $port } にアクセスできるか確認してください。
tunnel-unreachable-out = { $time } 以降、{ $to } に接続できません。ホストがオンラインで、このホストから { $port } にアクセスできるか確認してください。
tunnel-state-connecting = 接続中
tunnel-state-differs = 設定の不一致
tunnel-state-down = トンネル停止中
tunnel-state-listen = トンネルのポートが使用中
tunnel-state-port = ポートが使用中
tunnel-state-refused = 接続拒否
tunnel-state-service = サービス応答なし
tunnel-state-unknown = 状態不明
tunnel-state-unreachable = 転送先ホストに接続不可
tunnel-state-unreachable-entry = 入口ホストに接続不可
tunnel-silent = { $name } のトンネルサービスが応答しません。
tunnel-silent-note = トンネルの状態を読み取れません。サービス rokan-tunnel が実行中か確認してください。
tunnel-down = トンネルが動作していません。
tunnel-down-note = { $name } のインターフェイス rokan0 が動作していません。
tunnel-absent-note = { $name } のインターフェイス rokan0 にこのトンネルがありません。
tunnel-show-service = サービスを表示
tunnel-no-service = 転送先サービスが応答しません。
tunnel-no-service-note = { $name } の { $place } が接続を拒否しています。{ $service } が実行中か確認してください。
tunnel-no-service-unnamed = { $name } の { $place } が接続を拒否しています。サービスが実行中か確認してください。
tunnel-port-taken = { $name } の { $port } は別のプログラムが使用中です。
tunnel-port-taken-note = ポートが解放されると自動的に復旧します。
tunnel-state-deaf = トンネルのポートを使用不可
tunnel-port-refused = ファイアウォールのルールが { $port } を拒否しています：{ $rule }。先にそのルールを変更してください。
tunnel-port-failed = { $name } は { $port } で待ち受けできません。
tunnel-listen-note = このホストは現在トンネル接続を受け付けられません。自動的に再試行します。
tunnel-refused = { $from } から { $to } へのトンネル接続が拒否されました。
tunnel-refused-note = 2 台のホストに保存された鍵が一致していません。このポート転送を削除して追加し直してください。
tunnel-reapply = ポート転送を再適用
tunnel-reapply-button = 再適用…
tunnel-reapply-now = 再適用
tunnel-reapply-failed = 再適用できませんでした。
tunnel-reapply-restored = 再適用できませんでした。2 台のホストは元に戻されました。
tunnel-settled = ホストの設定が変更されたため、再適用は不要です。
tunnel-unchanged = 変更なし
tunnel-was = 変更前：{ $value }
tunnel-delete = このポート転送を削除しますか？
tunnel-delete-active = { $entry }:{ $port } は { $target } に転送されなくなります。切断される接続：{ $count }
tunnel-delete-idle = { $entry }:{ $port } は { $target } に転送されなくなります。
tunnel-delete-exit = { $entry } は { $target } の { $service } にアクセスできなくなります。
tunnel-delete-offline = { $name } は未接続のため、同時に削除できません。そのホストのトンネル設定は残り、次回の接続時に削除できます。
tunnel-delete-unread = { $name } のトンネル設定を読み取れないため、同時に削除できません。設定は残り、読み取り可能になった後に削除できます。
tunnel-delete-reason = { $reason }。現在削除できるのは { $name } 上の部分のみです。
tunnel-delete-part = { $name } 上の部分のみ削除しますか？
tunnel-delete-tunnel = { $name } とのトンネルを削除しますか？
tunnel-delete-too = { $name } とのトンネルも削除
tunnel-delete-here = この部分のみ削除
tunnel-delete-failed = 削除できませんでした。
tunnel-deleted = ポート転送を削除しました。
tunnel-kept = { $name } で削除できなかった項目：{ $what }。
tunnel-step-delete = { $name } の設定を削除
tunnel-unused = このトンネルを使用する転送は他にありません。{ $then }
tunnel-removes-both = 2 台のホストの TLS 直接接続サービスと { $port } の許可ルールも削除されます。
tunnel-removes-services = 2 台のホストの TLS 直接接続サービスも削除されます。
tunnel-removes-here = { $name } の TLS 直接接続サービスと { $port } の許可ルールも削除されます。
tunnel-removes-service = { $name } の TLS 直接接続サービスも削除されます。
tunnel-removes-shared = 他のトンネルに必要な TLS 直接接続サービスと許可ルールは残ります。
tunnel-removes-both-interfaces = 2 台のホストのインターフェイス rokan0 と { $port } の許可ルールも削除されます。
tunnel-removes-interfaces = 2 台のホストのインターフェイス rokan0 も削除されます。
tunnel-removes-interface-here = { $name } のインターフェイス rokan0 と { $port } の許可ルールも削除されます。
tunnel-removes-interface = { $name } のインターフェイス rokan0 も削除されます。
tunnel-removes-shared-interface = 他のトンネルに必要なインターフェイス rokan0 と許可ルールは残ります。
tunnel-others-reverted = { $name } のファイアウォールの変更と、その間に行われた他の変更を元に戻しました。
agent-uninstall-forwards = 次のポート転送が停止します
agent-uninstall-keeps = 次のポート転送は維持されます
agent-uninstall-forwards-unknown = ポート転送のリストを読み取れません。TLS 直接接続経由のポート転送がある場合は停止します。
agent-uninstall-ports = ファイアウォールは引き続き { $ports } を許可します。不要になったルールは、ファイアウォールで手動で削除する必要があります。
topology-entries = 入口 { $count }
topology-targets = 転送先 { $count }
topology-unsaved = 未保存
topology-gone = 相手側で削除済み
topology-offline = 未接続 { $count }
topology-unread = 読み取り不可 { $count }
topology-hidden = 転送が表示されていない可能性あり
topology-direction = 矢印は入口から転送先へ
topology-idle = 転送なし
topology-empty = ホスト間の転送なし
topology-empty-hint = ホスト右側の点から別のホストへドラッグすると、ポート転送を追加できます。
topology-drag = 別のホストへドラッグして転送を追加
topology-add = 転送を追加：{ $entry } → { $target }
topology-spoken = { $entry } から { $target } へ転送
topology-spoken-both = { $entry } と { $target } が相互に転送

ui-nav-costs = 費用
ui-settings-costs = 費用
ui-costs-reminder = 最初の通知
ui-costs-reminder-hint =
    { $n ->
        [0] 期限前の通知は送信されません
        [3] その後、期限の 1 日前と当日に再度通知します
        [7] その後、期限の 1 日前と当日に再度通知します
       *[other] その後、期限の 7 日前、1 日前、当日に再度通知します
    }
ui-costs-lookup = 期限日を自動で照会
ui-costs-lookup-hint = 7 日ごとにレジストリへ照会し、期限が近づくと毎日照会します。ドメインは該当するレジストリに送信され、一部のレジストリへの照会は暗号化されません
ui-costs-currency = 換算先の通貨
ui-costs-currency-hint = 欧州中央銀行が営業日ごとに公表する参考レートを使用します。概算用です
ui-costs-filter = 費用を絞り込む
ui-costs-todo = 要対応
ui-costs-todo-count = 要対応 { $n }
ui-costs-add-host = ホスト…
ui-costs-add-domains = ドメイン…
ui-costs-add-cost = 費用を追加
ui-costs-first-host = ホストを追加
ui-costs-first-domain = ドメインを追加
ui-costs-look-up = 今すぐ照会
ui-costs-look-up-all = すべてのドメインの期限日を照会
ui-costs-renewed = 更新済み
ui-costs-renew = 更新済み…
ui-costs-edit = 編集…
ui-costs-delete = 削除…
ui-costs-more = その他の操作
ui-costs-other-currency = その他の通貨…
ui-costs-failed = 費用の記録を読み取れません
ui-costs-no-hosts = 関連ホストなし
ui-costs-no-notes = メモなし
ui-costs-registry = レジストリ
ui-costs-pick-hosts = ホストを選択（任意）
ui-costs-pick-hosts-hint = 1 件の注文に複数のマシンが含まれる場合は、複数のホストを関連付けられます
ui-costs-due = 期限日
ui-costs-new-due = 新しい期限日
ui-costs-source = 期限日の取得元
ui-costs-by-hand = 手動入力
ui-costs-auto-renew = 自動更新
ui-costs-on = オン
ui-costs-off = オフ
ui-costs-optional = 任意
ui-costs-vendors = 使用したことのある事業者
ui-costs-price-currency = 通貨
ui-costs-cycle = 支払い周期
ui-costs-cycle-month = 毎月
ui-costs-cycle-quarter = 3 か月ごと
ui-costs-cycle-half-year = 半年ごと
ui-costs-cycle-year = 毎年
ui-costs-cycle-two-years = 2 年ごと
ui-costs-cycle-three-years = 3 年ごと
ui-costs-cycle-custom = カスタム
ui-costs-cycle-once = 一回払い
ui-costs-cycle-usage = 従量課金
ui-costs-every = 間隔
ui-costs-unit = 単位
ui-costs-unit-day = 日
ui-costs-unit-month = か月
ui-costs-unit-year = 年
ui-costs-domains-hint = 1 行に 1 つ、サブドメインは含めません
ui-costs-results = 照会結果
ui-costs-domains-note = 価格、更新方法、事業者は上記のすべてのドメインに適用され、追加後に個別に変更できます
ui-costs-reminders = 通知
ui-costs-reminders-hint = Rokan が起動していてロックされていないときにのみ送信されます。逃した通知は次回起動時に送信されます
ui-costs-totals = 合計
ui-date-placeholder = 年-月-日
ui-date-calendar = カレンダーを開く
ui-date-previous-month = 前の月
ui-date-next-month = 次の月
ui-costs-reminder-days = { $n } 日前
hosts-column-expires = 期限
costs-all = すべての費用
costs-of-hosts = ホストの費用
costs-of-domains = ドメインの費用
costs-unrecorded = 未記録のホスト
costs-undated = 期限日が未入力
costs-scope-all = すべて
costs-scope-hosts = ホスト
costs-scope-domains = ドメイン
costs-scope-vendors = 事業者
costs-scope-missing = 要補足
costs-yearly = 年額
costs-monthly = 月平均
costs-soon = 今後 30 日以内に期限
costs-expired-included = 期限切れ { $count } を含む
costs-rates = レート { $date } · 欧州中央銀行の参考レート（概算用）
costs-rates-stale = レート { $date }、現在更新できません
costs-own-currencies = 元の通貨で表示
costs-skipped = 対象外：{ $items }
costs-unpriced = 価格未入力 { $count }
costs-once-count = 一回払い { $count }
costs-unrated = { $amount }（レートなし）
costs-currency = { $currency }に換算
costs-currency-none = 換算しない
costs-column-name = 名前
costs-column-vendor = 事業者
costs-column-price = 更新価格
costs-column-monthly = 月額換算
costs-column-due = 期限
costs-column-left = 残り
costs-column-renewal = 更新
costs-section-expired = 期限切れ
costs-section-soon = 30 日以内
costs-section-later = それ以降
costs-section-none = 期限なし
costs-hosts-count = ホスト { $count }
costs-unset = 未入力
costs-once = 一回払い
costs-usage = 従量課金
costs-auto = 自動
costs-manual = 手動
costs-days = { $count } 日
costs-today = 本日期限
costs-overdue = { $count } 日超過
costs-price-month = { $price } / 月
costs-price-quarter = { $price } / 四半期
costs-price-half-year = { $price } / 半年
costs-price-year = { $price } / 年
costs-price-days = { $price } / { $count } 日
costs-price-months = { $price } / { $count } か月
costs-price-years = { $price } / { $count } 年
costs-price-usage = 約 { $price } / 月
costs-renewal = 更新方法
costs-renewal-auto = 自動更新
costs-renewal-manual = 手動更新
costs-converted-title = 換算
costs-converted = { $month } / 月 · { $year } / 年
costs-registry-expires = 期限日
costs-registrar = レジストラ
costs-status = 状態
costs-looked = 最終照会
costs-unpublished = 非公開
costs-phase-active = 正常
costs-phase-auto-renewed = 自動更新の猶予期間
costs-phase-redemption = 回復猶予期間
costs-phase-pending-delete = 削除待ち
costs-unregistered = 未登録
costs-unpublished-note = レジストリは期限日を公開していません。手動で入力し、更新後に変更してください。
costs-unconfirmed = 更新済みか未確認です。
costs-unconfirmed-note = レジストリが { $date } まで自動延長しました。未払いの場合は取り消されます
costs-redemption = ドメインは回復猶予期間中で、まもなく削除されます。
costs-redemption-note = 回復の可否と費用はレジストラに確認してください
costs-pinned-note = 期限日は手動で入力されています。レジストリでは { $date } です。
costs-not-found = レジストリにこのドメインはありません。つづりを確認してください。
costs-not-found-note = サブドメインを含まない、登録済みのドメインを入力
costs-offline = レジストリに接続できません。後で自動的に再試行します。
costs-offline-once = レジストリに接続できません。
costs-offline-note = 最後に成功した照会：{ $time }
costs-limited = 照会の回数が多すぎます。{ $time } 以降に再試行します。
costs-limited-once = 照会の回数が多すぎます。しばらくしてからもう一度お試しください。
costs-refused = レジストリが照会を拒否しています。手動で入力し、更新後に変更してください。
costs-unreadable = レジストリの応答を認識できません。手動で入力してください。
costs-unsupported = このサフィックスの照会サービスはありません。手動で入力し、更新後に変更してください。
costs-empty = 費用の記録はありません
costs-empty-note = ホストとドメインの更新価格と期限日を記録すると、期限前に通知が届きます。
costs-no-match = 一致する費用はありません
costs-all-recorded = すべてのホストに費用の記録があります
costs-read-failed = 保管庫を読み取れませんでした。記録は変更されていません。
costs-delete = 「{ $name }」の費用の記録を削除しますか？
costs-delete-host = 価格、期限日、メモを削除し、通知を停止します。関連付けたホストには影響しません。
costs-delete-domain = 価格、期限日、メモを削除し、通知と照会を停止します。ドメイン自体には影響しません。
costs-host-none = 未記録
costs-host-shared = { $name } · 共用ホスト { $count }
costs-notice-ahead = { $count } 日後に期限（{ $date }）
costs-notice-tomorrow = 明日期限（{ $date }）
costs-notice-price = { $text }、更新価格 { $price }
costs-notice-today = 本日期限、未更新
costs-notice-overdue = { $count } 日超過、未更新
costs-notice-auto =
    { $count ->
        [0] 本日自動更新（{ $date }）
       *[other] { $count } 日後に自動更新（{ $date }）
    }
costs-notice-auto-price = { $text }、{ $price }
costs-notice-many = まもなく期限 { $count }
costs-notice-names = { $names } など { $count }
costs-form-host = ホストの費用を追加
costs-form-domains = ドメインを追加
costs-form-edit = 「{ $name }」を編集
costs-form-renew = 「{ $name }」を更新済みにする
costs-form-add-count = 追加 { $count }
costs-form-estimate = 月額の見積もり
costs-form-yearly = 換算 { $price } / 年
costs-form-vendor-hint = 既定ではレジストラを使用
costs-form-lookup-note = 照会時、ドメインは該当するレジストリに送信されます。一部のレジストリへの照会は暗号化されません。自動照会は「設定 · 費用」で無効にできます。
costs-form-manual-note = レジストリでは { $date } です。手動で入力すると自動更新されなくなります。
costs-form-renew-price = 更新価格（{ $currency }）
costs-form-renew-note = 元の期限日 { $date }、周期 { $cycle }。価格が変わった場合はここで変更してください。以後は新しい価格で計算します。
costs-form-no-name = 名前を入力してください
costs-form-long-name = 名前が長すぎます
costs-form-invalid-amount = 有効な金額を入力してください
costs-form-large-amount = 金額が大きすぎます
costs-form-precise-amount = { $currency } の小数は { $count } 桁までです
costs-form-invalid-every = 1–{ $max } で入力してください
costs-form-invalid-date = 有効な日付を入力してください（例：2027-01-01）
costs-form-long-notes = メモが長すぎます
costs-form-no-domains = ドメインを 1 つ以上入力してください
costs-form-many-domains = 一度に追加できるドメインは { $max } 件までです。残りは表示されていません
costs-result-asking = 照会中
costs-result-waiting = 照会待ち
costs-result-not-asked = 未照会
costs-result-unpublished = レジストリは期限日を公開していません
costs-result-refused = レジストリが照会を拒否しています
costs-result-unsupported = このサフィックスの照会サービスはありません
costs-result-failed = 照会に失敗しました。後で自動的に再試行します
costs-result-unreadable = レジストリの応答を認識できません
costs-result-not-found = レジストリにこのドメインはありません。登録済みのドメインを入力してください
costs-result-recorded = 費用の記録があるため追加しません
costs-result-invalid = 有効なドメインではありません
currency-cny = 人民元
currency-usd = 米ドル
currency-eur = ユーロ
currency-gbp = 英ポンド
currency-jpy = 日本円
currency-hkd = 香港ドル
currency-twd = 新台湾ドル
currency-krw = 韓国ウォン
currency-sgd = シンガポールドル
currency-rub = ロシアルーブル
currency-aud = オーストラリアドル
currency-cad = カナダドル
currency-nzd = ニュージーランドドル
currency-chf = スイスフラン
currency-sek = スウェーデンクローナ
currency-nok = ノルウェークローネ
currency-dkk = デンマーククローネ
currency-isk = アイスランドクローナ
currency-pln = ポーランドズウォティ
currency-czk = チェココルナ
currency-huf = ハンガリーフォリント
currency-ron = ルーマニアレウ
currency-uah = ウクライナフリヴニャ
currency-kzt = カザフスタンテンゲ
currency-try = トルコリラ
currency-ils = イスラエル新シェケル
currency-aed = UAE ディルハム
currency-inr = インドルピー
currency-idr = インドネシアルピア
currency-myr = マレーシアリンギット
currency-php = フィリピンペソ
currency-thb = タイバーツ
currency-vnd = ベトナムドン
currency-brl = ブラジルレアル
currency-mxn = メキシコペソ
currency-zar = 南アフリカランド
win-setup-key-mismatch = ホスト鍵が接続情報と一致しないため、接続を中止しました。ホストでコマンドをもう一度実行し、新しい接続情報を貼り付けてください。
win-setup-entry = Windows ホストを追加…
win-setup-title = Windows ホストを追加
win-setup-step-open = Windows パソコンで PowerShell を管理者として開く
win-setup-step-open-note = 「スタート」ボタンを右クリックし、「Windows PowerShell（管理者）」または「ターミナル（管理者）」を選択
win-setup-step-run = 次のコマンドを実行
win-setup-run-note = 通常 2～5 分、実行は 1 回のみ
win-setup-does-install = OpenSSH サーバーをインストールして起動。SSH 鍵でのログインのみ許可し、パスワードログインは無効
win-setup-does-keep = 既存の OpenSSH サーバーは設定を維持し、この Rokan の公開鍵のみ追加
win-setup-source = 接続を許可する範囲
win-setup-source-lan = ローカルネットワーク
win-setup-source-tailscale = ローカルネットワークと Tailscale
win-setup-source-any = すべてのアドレス
win-setup-any-warning = 「すべてのアドレス」を選択すると、このホストに到達できるすべてのデバイスが接続を試行できます。Rokan が設定したサーバーへのログインは引き続き SSH 鍵のみです。
win-setup-step-paste = コマンドの最後に表示された接続情報を貼り付け
win-setup-paste-hint = ホスト鍵のフィンガープリントを含み、初回接続時に自動で照合
win-setup-placeholder = ユーザー名@アドレス:ポート フィンガープリント
win-setup-agent = 接続後にエージェントをインストール
win-setup-agent-note = システム権限で実行。監視とデスクトッププレビューに使用
win-setup-incomplete = 接続情報が不完全です。コマンドの最後に表示された行全体を貼り付けてください。
win-setup-unreachable = { $address } に接続できません。両方のデバイスが同じローカルネットワークにあり、ホストがスリープしていないことを確認してください。
win-setup-connecting = 接続中…
win-setup-key-name = Windows ホスト（未使用）
win-agent-absent = エージェントをインストールすると、監視、プロセス、デスクトッププレビューを表示できます。
win-agent-root-note = エージェントはシステム権限で実行されます。
win-agent-admin = エージェントのインストールには管理者アカウントが必要です。
win-agent-admin-note = 現在のアカウント { $user } は管理者ではありません。ターミナルとファイルは引き続き使用できます。
win-agent-old = このホストはエージェントに対応していません。
win-agent-old-note = エージェントには 64 ビットの Windows 10 1809、Windows Server 2019 以降が必要で、SSH の既定のシェルが PowerShell またはコマンドプロンプトである必要があります。
win-agent-blocked = ホストのセキュリティソフトがエージェントのファイルを削除しました。セキュリティソフトで許可してから再試行してください。
win-agent-undone = エージェントを起動できなかったため、今回のインストールを取り消しました。
win-agent-stopped = エージェントは実行されていません。
win-agent-uninstall-body = 監視、デスクトッププレビュー、AI によるデスクトップの利用が停止します。エージェントのみのアンインストールは SSH 接続に影響しません。
win-openssh-remove = OpenSSH サーバーも削除
win-openssh-remove-note = 削除後はこのホストに接続できなくなります
win-openssh-removing = OpenSSH サーバーを削除中…
win-openssh-removed = 「{ $host }」から OpenSSH サーバーを削除しました。ホストを再起動するとクリーンアップが完了します。
win-openssh-failed = 「{ $host }」から OpenSSH サーバーを削除できません。
win-openssh-unconfirmed = 「{ $host }」の OpenSSH サーバーが削除されたか確認できません。
desktop-section = デスクトップ
desktop-loading = デスクトップを読み込み中
desktop-locked = ロック中
desktop-locked-note = ロック解除後に再び表示されます
desktop-no-user = サインイン中のユーザーなし
desktop-no-user-note = サインイン後に表示されます
desktop-other-user = ほかのユーザーが使用中
desktop-other-user-note = そのユーザーのサインアウト後に再び表示されます
desktop-stopped = プレビュー停止済み
desktop-stopped-note = ホストのユーザーが停止しました
desktop-reopen = 再びオンにする
desktop-off = プレビューはオフ
desktop-open = オンにする
desktop-needs-agent = エージェント未インストール
desktop-needs-agent-note = インストール後にデスクトップと使用率が表示されます
desktop-agent-unsupported = エージェント非対応のホスト
desktop-agent-system-note = 64 ビットの Windows 10 1809、Windows Server 2019 以降が必要です
desktop-agent-shell-note = SSH の既定のシェルは PowerShell またはコマンドプロンプトである必要があります
desktop-agent-admin = 管理者アカウントが必要
desktop-agent-admin-note = 現在のアカウント { $user } は管理者ではないため、エージェントをインストールできません
desktop-agent-stopped = エージェント停止中
desktop-agent-newer = エージェントのバージョンが新しい
desktop-agent-newer-note = Rokan を更新すると使用できます
desktop-failed = デスクトップを読み込めません
desktop-no-metrics = 使用率データなし
desktop-open-files = ファイルパネルを開く
desktop-close-preview = プレビューをオフにする
desktop-open-preview = プレビューをオンにする
desktop-cards-option = デスクトップホストをカードで表示
desktop-metrics-note = カードの使用率は選択した列に従います
desktop-monitors = ディスプレイ { $n } 台
desktop-monitor = ディスプレイ { $n }
desktop-user = サインイン中のユーザー
desktop-preview-setting = 概要にデスクトッププレビューを表示
desktop-next-monitor = ディスプレイを切り替え、現在 { $n } / { $total }
desktop-picture = { $host } のデスクトッププレビュー
desktop-ai-setting = AI によるデスクトップの使用を許可
desktop-ai-note = アクセスキーにもデスクトップの権限が必要です
desktop-ai-stopped = ホストのユーザーが停止しました · { $when }
desktop-ai-allow = 再び許可
desktop-setting-failed = 「{ $host }」のデスクトップ設定の変更に失敗しました — { $reason }
win-manage-install-note = Windows ではエージェントでホストの監視、プロセスとサービスの表示、デスクトップのプレビューができます。

ui-nav-plugins = プラグイン
ui-plugins-search = プラグインを検索
ui-plugins-all = すべてのプラグイン
ui-plugins-place = 実行場所
ui-plugins-about = 説明
ui-plugins-facts = 情報
ui-plugins-themes = 配色
ui-plugins-from = プラグインから
ui-plugins-open-host = このホストのプラグインページを開く
ui-plugins-updates-count = 更新あり { $n }
