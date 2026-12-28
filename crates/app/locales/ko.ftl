language-name = 한국어

hosts-count =
    { $n ->
       *[other] 호스트 { $n }개
    }

time-just-now = 방금
time-minutes-ago =
    { $n ->
       *[other] { $n }분 전
    }
time-hours-ago =
    { $n ->
       *[other] { $n }시간 전
    }
time-today = 오늘 { $time }
time-tomorrow = 내일 { $time }
time-yesterday = 어제 { $time }
date-month-day = { $month }월 { $day }일
calendar-title = { $year }년 { $month }월
calendar-weekday =
    { $day ->
        [1] 월
        [2] 화
        [3] 수
        [4] 목
        [5] 금
        [6] 토
       *[7] 일
    }

duration-short-week = { $n }주
duration-short-day = { $n }일
duration-short-hour = { $n }시간
duration-short-minute = { $n }분
duration-short-second = { $n }초
duration-short-pair = { $first } { $second }
duration-seconds =
    { $s ->
       *[other] { $s }초
    }
duration-minutes =
    { $m ->
       *[other] { $m }분 { $s }초
    }
duration-hours =
    { $h ->
       *[other] { $h }시간 { $m }분
    }
duration-days =
    { $d ->
       *[other] { $d }일 { $h }시간
    }
remaining-minutes =
    { $m ->
       *[other] { $m }분
    }
remaining-hours =
    { $h ->
       *[other] { $h }시간
    }

boot-root-missing = 키체인에 마스터 키가 없습니다. 재설정하면 기존 자격 증명 보관함은 다른 이름으로 보존되며 호스트와 그룹은 유지됩니다. 저장된 비밀번호와 개인 키는 복구할 수 없으므로 다시 입력해야 합니다.
    .windows = Windows 자격 증명 관리자에 마스터 키가 없습니다. 재설정하면 기존 자격 증명 보관함은 다른 이름으로 보존되며 호스트와 그룹은 유지됩니다. 저장된 비밀번호와 개인 키는 복구할 수 없으므로 다시 입력해야 합니다.
    .linux = 시스템 키링에 마스터 키가 없습니다. 재설정하면 기존 자격 증명 보관함은 다른 이름으로 보존되며 호스트와 그룹은 유지됩니다. 저장된 비밀번호와 개인 키는 복구할 수 없으므로 다시 입력해야 합니다.
boot-root-missing-recoverable = 키체인에 마스터 키가 없습니다. 저장해 둔 복구 키로 로그인 정보를 복구할 수 있습니다. 복구 키가 없으면 재설정해야 합니다.
    .windows = Windows 자격 증명 관리자에 마스터 키가 없습니다. 저장해 둔 복구 키로 로그인 정보를 복구할 수 있습니다. 복구 키가 없으면 재설정해야 합니다.
    .linux = 시스템 키링에 마스터 키가 없습니다. 저장해 둔 복구 키로 로그인 정보를 복구할 수 있습니다. 복구 키가 없으면 재설정해야 합니다.

hosts-column-name = 이름
hosts-column-host = 주소
hosts-column-user = 사용자
hosts-column-port = 포트
hosts-column-group = 그룹
hosts-column-tags = 태그
hosts-column-last-used = 마지막 사용
hosts-column-auth = 로그인 방식
hosts-column-status = 상태
hosts-column-cpu = CPU
hosts-column-memory = 메모리
hosts-column-disk = 디스크
hosts-column-load = 부하
hosts-column-network = 네트워크 ↓ / ↑
hosts-column-uptime = 가동 시간
hosts-column-os = 시스템
hosts-column-latency = 지연 시간
hosts-column-actions = 작업
hosts-column-not-sortable = 정렬할 수 없는 열입니다
hosts-ungrouped = 그룹 없음
hosts-auth-password = 비밀번호
hosts-auth-key = SSH 키
hosts-auth-agent = 로컬 ssh-agent
hosts-auth-keyboard-interactive = 키보드 대화형
hosts-delete-in-use = { $name }은(는) { $by }의 점프 호스트입니다

editor-copy-name = { $name } 복사본
editor-host-missing = 호스트가 없습니다
editor-port-invalid = 포트는 1~65535 범위여야 합니다
editor-proxy-host-missing = 프록시 호스트가 없습니다
editor-proxy-port-invalid = 프록시 포트는 1~65535 범위여야 합니다
editor-tags-invalid = 태그는 최대 16개까지 지정할 수 있으며 각 태그는 쉼표와 제어 문자를 제외한 1~32자여야 합니다
editor-password-reentry = 대상이 변경되었습니다. 비밀번호를 다시 입력하세요
editor-proxy-password-reentry = 대상이 변경되었습니다. 프록시 비밀번호를 다시 입력하세요
editor-password-clear-undone = 다른 곳에서 변경되어 비밀번호 지우기가 취소되었습니다
editor-proxy-password-clear-undone = 다른 곳에서 변경되어 프록시 비밀번호 지우기가 취소되었습니다
editor-host-key-not-found = 호스트 키를 찾을 수 없습니다
editor-deployment-no-action = 이 배포 기록에 가능한 작업이 없습니다
editor-keepalive-off = 끔
editor-keepalive-seconds =
    { $seconds ->
       *[other] { $seconds }초
    }
editor-startup-invalid = 시작 명령은 1024자 이내의 한 줄이어야 합니다
editor-test-passed =
    { $latency ->
       *[other] { $latency } ms · { $system } · 지문 { $fingerprint }
    }
editor-test-passed-bare =
    { $latency ->
       *[other] { $latency } ms · 지문 { $fingerprint }
    }

deployment-write-pending = 쓰기 대기 중
deployment-write-unknown = 결과 알 수 없음
deployment-write-written = 기록됨
deployment-write-already-present = 이미 있음
deployment-write-already-present-restricted = 이미 있음(제한됨)
deployment-write-unsupported = 지원 안 함
deployment-write-failed = 실패
deployment-verify-not-run = 미확인
deployment-verify-verified = 확인됨
deployment-verify-verified-second-factor = 확인됨(2차 인증 필요)
deployment-verify-rejected = 검증 실패
deployment-verify-pending = 확인 대기 중
deployment-detail-rejected = 디렉터리나 파일 권한이 너무 넓거나 AuthorizedKeysFile이 기본 위치에 없거나 기존 항목에 제한이 있을 수 있습니다
deployment-detail-unsupported = 직접 추가할 공개 키
deployment-source-external = 외부 배포
deployment-revoke-sent = 철회 중
deployment-revoke-revoked = 철회됨
deployment-revoke-kept = 철회 안 됨
deployment-revoke-manual = 직접 삭제해야 합니다
deployment-revoke-no-line = 호스트에 해당 줄이 없습니다
deployment-revoke-no-file = 호스트에 authorized_keys가 없습니다
deployment-revoke-by-confirmation = 수동 확인 후 철회됨
deployment-revoke-still-accepted = 호스트가 여전히 이 공개 키를 허용합니다. AuthorizedKeysFile을 확인하세요
deployment-revoke-unchecked = 호스트의 키 허용 여부를 확인하지 않았습니다
deployment-revoke-ambiguous = authorized_keys에 같은 줄이 여러 개 있습니다
deployment-revoke-changed = 철회 중 줄이 변경되었습니다
deployment-revoke-denied = 쓰기 권한이 없습니다
deployment-revoke-failed = 철회 실패
deployment-revoke-target-changed = 대상이 변경되었습니다
deployment-revoke-no-record = 기록된 줄 없음
deployment-revoke-in-use = { $by }에서도 사용 중

keys-default-name = ed25519 키 { $date }
keys-delete-in-use = { $by }에서 사용 중
keys-deploy-busy = 배포 중
keys-record-added = 추가됨

theme-builtin-dark = 다크
settings-theme-not-found = 테마를 찾을 수 없습니다
settings-theme-invalid = 테마 파일이 올바르지 않습니다
settings-language-invalid = 언어 태그가 올바르지 않습니다
settings-shortcut-key = 지원되지 않는 키입니다
settings-shortcut-terminal = 터미널 전용 단축키입니다
settings-shortcut-reserved = 시스템 또는 메뉴에서 사용 중입니다
settings-shortcut-modifier = Command 또는 Control이 필요합니다
    .windows = Ctrl이 필요합니다
    .linux = Ctrl이 필요합니다

error-data-dir-locked = 다른 Rokan 프로세스가 데이터 디렉터리를 사용 중입니다
error-data-dir-io = 데이터 디렉터리를 읽거나 쓸 수 없습니다
error-io = 파일 읽기 또는 쓰기에 실패했습니다
error-themes-unreadable = 테마 폴더 { $file }을(를) 읽을 수 없습니다. 기본 제공 테마만 사용할 수 있습니다
error-unavailable = 현재 사용할 수 없음
error-terminal-thread = 터미널 새로 고침 스레드를 시작할 수 없습니다.
error-local-user-unknown = 로컬 사용자 이름을 알 수 없습니다
error-keystore-unavailable = 키체인을 사용할 수 없습니다
    .windows = Windows 자격 증명 관리자를 사용할 수 없습니다
    .linux = 시스템 키링을 사용할 수 없음
error-keystore-rejected = 키체인 접근이 거부되었습니다
    .linux = 시스템 키링 접근이 거부됨
error-root-change-interrupted = 마스터 키 변경이 중단되었습니다. Rokan을 종료하고 다시 열어 계속하세요.
error-keystore-changed = Rokan이 쓰는 동안 키체인 항목이 변경되었습니다. 다시 시도하세요.
    .windows = Rokan이 쓰는 동안 Windows 자격 증명 관리자 항목이 변경되었습니다. 다시 시도하세요.
    .linux = Rokan이 쓰는 동안 시스템 키링 항목이 변경되었습니다. 다시 시도하세요.
error-keystore-unconfirmed = 키체인 변경을 확인할 수 없습니다. Rokan을 종료한 뒤 다시 열어 어떤 비밀번호가 적용되는지 확인하세요.
    .windows = Windows 자격 증명 관리자 변경을 확인할 수 없습니다. Rokan을 종료한 뒤 다시 열어 어떤 비밀번호가 적용되는지 확인하세요.
    .linux = 시스템 키링 변경을 확인할 수 없습니다. Rokan을 종료한 뒤 다시 열어 어떤 비밀번호가 적용되는지 확인하세요.
error-vault-slots = 키체인의 보관함 항목이 손상되었거나 지원되지 않습니다
    .windows = Windows 자격 증명 관리자의 보관함 항목이 손상되었거나 지원되지 않습니다
    .linux = 시스템 키링의 보관함 항목이 손상되었거나 지원되지 않습니다
error-vault-mismatch = 데이터베이스와 키체인 항목이 서로 다른 보관함에 속합니다
    .windows = 데이터베이스와 Windows 자격 증명 관리자 항목이 서로 다른 보관함에 속합니다
    .linux = 데이터베이스와 시스템 키링 항목이 서로 다른 보관함에 속합니다
error-vault-root-reappeared = 시작 중 키체인 항목이 변경되었습니다
    .windows = 시작 중 Windows 자격 증명 관리자 항목이 변경되었습니다
    .linux = 시작 중 시스템 키링 항목이 변경되었습니다
error-vault-recovery-needed = 재설정이 중단되어 남은 파일을 직접 복구해야 합니다
error-vault-format =
    { $version ->
       *[other] 로그인 정보 형식 버전 { $version }은(는) 지원되지 않습니다
    }
error-vault-store = 데이터베이스 오류
error-vault-crypto = 로그인 정보를 복호화할 수 없습니다
error-vault-rng = 난수 생성기를 사용할 수 없습니다
error-vault-wrong-password = 비밀번호가 틀렸습니다
error-recovery-word-count =
    { $count ->
       *[other] 복구 키는 24단어입니다. 입력한 단어 수는 { $count }개입니다.
    }
error-recovery-unknown-word =
    { $position ->
       *[other] { $position }번째 단어는 복구 키에 사용할 수 없습니다.
    }
error-recovery-checksum = 유효한 복구 키가 아닙니다. 잘못 옮긴 단어가 있는지 확인하세요.
error-recovery-other-vault = 다른 Rokan 보관함의 복구 키입니다.
error-vault-not-recoverable = 저장된 데이터가 손상되어 복구 키로 복구할 수 없습니다.
error-password-empty = 비밀번호를 입력하세요.
error-backup-password = 백업을 내보내려면 잠금 비밀번호를 입력하세요.
error-backup-not-a-backup = Rokan 백업 파일이 아닙니다.
error-backup-too-large = 백업 파일이 너무 큽니다.
error-backup-other-root = 복구 키가 다릅니다. 백업을 만든 Rokan의 복구 키를 입력하세요.
error-backup-other-vault = 같은 복구 키를 쓰는 다른 Rokan 보관함의 백업이므로 여기서는 복원할 수 없습니다.
error-backup-damaged = 백업 파일이 손상되었거나 변경되었습니다.
error-backup-unsafe = 백업 데이터가 검증을 통과하지 못해 복원할 수 없습니다.
error-backup-in-data-dir = Rokan 데이터 폴더 외부에 백업을 저장하세요.
error-restore-stale = 백업 확인 결과가 더 이상 유효하지 않습니다. 파일을 다시 선택하세요.
error-restore-may-finish = { $error } 다음에 Rokan을 열 때 복원이 완료될 수 있습니다. 중지하려면 복원을 취소하세요.
error-restore-item-missing = 필요한 키체인 항목이 없어 복원이 완료되지 않았습니다.
    .windows = 필요한 Windows 자격 증명 관리자 항목이 없어 복원이 완료되지 않았습니다.
    .linux = 필요한 시스템 키링 항목이 없어 복원이 완료되지 않았습니다.
error-restore-staged = 복원 완료 대기 중입니다. 먼저 Rokan을 종료하고 다시 여세요.
error-vault-password-required = 이 컴퓨터에는 시스템 키 서비스가 없어 잠금 비밀번호가 필요합니다.
lock-wait =
    { $seconds ->
       *[other] 비밀번호 오류 횟수가 너무 많습니다. { $seconds }초 후 다시 시도하세요.
    }
error-connection-not-found = 호스트를 찾을 수 없습니다
error-connection-in-use =
    { $count ->
       *[other] 호스트 { $count }개에서 점프 호스트로 사용 중
    }
error-connection-jump-cycle = 점프 경로에 호스트 자체가 포함되어 있습니다
error-connection-nested-jump = 점프 호스트에는 다른 점프 호스트나 프록시를 설정할 수 없습니다
error-connection-incomplete = 호스트 설정을 확인하세요
error-connection-invalid = 잘못된 값 — { $field }
error-host-settings-changed = 작업 중에 호스트 설정이 변경되었습니다. 다시 시도하세요
error-connection-changed = 이 호스트의 설정이 다른 곳에서 변경됨
error-key-need-passphrase = 암호화된 개인 키입니다. 암호 문구가 필요합니다
error-key-bad-passphrase = 암호 문구가 틀렸습니다
error-key-too-many-rounds = 키 암호화 반복 횟수가 너무 많습니다
error-key-name = 키 이름은 제어 문자를 제외한 1~64자여야 합니다
error-key-unsupported = 지원되지 않는 키 유형 — { $algorithm }
error-key-malformed = 올바른 OpenSSH 개인 키가 아닙니다
error-key-not-found = 키를 찾을 수 없습니다
error-key-deploying = 키 배포 중
error-key-in-use =
    { $count ->
       *[other] 호스트 { $count }개에서 사용 중
    }
error-ssh-io = 네트워크 오류
error-ssh-timeout = 연결 시간 초과
error-ssh-proxy = 프록시 오류
error-ssh-host-key-rejected = 호스트 키가 거부되었습니다
error-ssh-auth = 인증 실패
error-ssh-protocol = SSH 프로토콜 오류
error-ssh-host-key = { $host }의 호스트 키를 신뢰할 수 없습니다
error-ssh-channel = 세션 채널 오류
error-locked = Rokan 잠김
error-command-output = 명령 출력이 한도를 초과했습니다
error-command-deadline = 명령 시간 초과
error-deployment-changed = 배포 기록 또는 대상이 변경되어 목록을 새로 고쳤습니다
error-key-revoke-no-alternative = 확인된 다른 로그인 방식이 없습니다
error-key-revoke-confirm = 다른 로그인 방식에 필요한 상호 작용을 수행할 수 없습니다
error-key-revoke-rejected = 다른 로그인 방식이 거부되었습니다(터치가 필요한 에이전트 키 포함). 다른 방식을 쓰거나 공개 키를 직접 삭제하세요
error-key-revoke-in-use =
    { $count ->
       *[other] 같은 계정의 다른 호스트 { $count }개에서 사용 중
    }
error-key-revoke-first =
    { $count ->
       *[other] 철회되지 않은 배포 { $count }개
    }
error-key-revoke-kept = 철회하지 못함 — { $reason }
error-forward-port-in-use = 이미 사용 중인 포트입니다
error-forward-permission-denied = 이 포트에서 수신할 권한이 없습니다
error-forward-bind = 이 포트에서 수신할 수 없습니다
error-import-stale = 미리 보기가 오래되었습니다
error-import-bad-index = 가져올 항목이 미리 보기와 일치하지 않습니다
error-import-overwrite-twice = 두 행이 같은 호스트를 덮어씁니다
error-import-key-unconfirmed = 가져오기에 사용할 개인 키를 확인하지 않았습니다
error-source-not-found = { $file }을(를) 찾을 수 없습니다
error-source-unreadable = { $file }을(를) 읽을 수 없습니다
error-source-too-large = { $file } 파일이 너무 큽니다
error-source-not-utf8 = { $file } 파일이 UTF-8 텍스트가 아닙니다
error-source-malformed-line =
    { $line ->
       *[other] { $file }, { $line }행 형식 오류
    }
error-source-malformed = { $file } 형식 오류
error-source-version =
    { $version ->
       *[other] 지원되지 않는 형식 버전 — { $version }
    }
error-file-not-found = 파일 또는 디렉터리가 없습니다
error-file-permission = 권한이 없습니다
error-file-unsupported = 호스트가 이 작업을 지원하지 않습니다
error-file-refused = 호스트가 작업을 거부했습니다
error-file-protocol = 호스트 응답이 SFTP 프로토콜을 따르지 않습니다
error-file-too-many = 항목이 너무 많아 표시할 수 없습니다
error-file-timeout = 호스트가 응답하지 않습니다
error-file-closed = SFTP 세션이 닫혔습니다
error-file-local-not-found = 로컬 파일 또는 디렉터리가 없습니다
error-file-local-permission = 로컬 파일 접근 권한이 없습니다
error-file-local-full = 로컬 디스크가 가득 찼습니다
error-file-local = 로컬 파일 읽기 또는 쓰기에 실패했습니다
error-file-invalid = 잘못된 경로입니다
error-file-exists = 대상이 이미 있습니다
error-file-not-a-file = 일반 파일이 아닙니다
error-file-busy = 이미 전송 중인 파일입니다
error-file-cannot-replace = 이 호스트는 기존 파일을 교체할 수 없습니다. 먼저 삭제한 뒤 다시 전송하세요
error-file-source-changed = 전송 중 원본 파일이 변경되었습니다
error-file-mismatch = 전송 내용이 일치하지 않습니다
error-file-unverified = 전송 내용을 검증할 수 없습니다
error-file-unconfirmed = 마지막 단계에서 연결이 끊겼습니다. 대상 파일을 확인하세요

files-not-connected = 세션이 연결되지 않았습니다
files-no-session = 이 세션에는 원격 파일이 없습니다
files-reveal-hidden = 숨김 파일은 표시되지 않습니다
files-list-changed = 목록이 변경되었습니다. 다시 시도하세요
files-route-changed = 호스트 설정이 변경되었습니다. 계속 탐색하려면 세션을 다시 연결하세요
files-not-usable = 파일 이름이 올바르지 않아 “{ $name }” 작업을 수행할 수 없습니다
files-invalid-name = 이름은 비워 두거나 /를 포함할 수 없습니다
files-name-exists = 같은 이름의 항목이 이미 있습니다
files-delete-failed = “{ $name }” 삭제 실패 — { $reason }
files-move-not-folder = 대상이 폴더가 아닙니다
files-move-into-itself = “{ $name }”을(를) 자체 내부로 이동할 수 없습니다
files-move-failed = 이동 안 됨 — { $name } ({ $reason })
files-move-unconfirmed = { $name } 결과를 알 수 없습니다({ $reason }). 대상을 확인하세요
files-mode-kind = 권한은 파일과 폴더에만 적용되며 “{ $name }”에는 적용할 수 없습니다
files-mode-unknown = 호스트가 권한을 제공하지 않았습니다
files-mode-unconfirmed = 항목이 변경되었거나 권한이 적용되지 않았습니다
files-mode-failed = “{ $name }” 권한 변경 실패 — { $reason }
files-special = “{ $name }”은(는) 특수 파일이라 전송할 수 없습니다
files-column-name = 이름
files-column-size = 크기
files-column-modified = 수정일
files-column-mode = 권한
files-column-owner = 소유자
transfer-not-found = 이 전송은 더 이상 존재하지 않습니다
transfer-folder-link = “{ $name }”은(는) 폴더의 심볼릭 링크이므로 따라가지 않습니다
transfer-status-verifying = 검증 중
transfer-status-reconnecting = 연결이 끊겨 다시 연결하는 중
transfer-note-restarted-unverifiable = 호스트가 전송된 부분을 검증할 수 없어 처음부터 다시 시작했습니다
transfer-note-restarted-mismatch = 전송된 부분이 원본과 달라 처음부터 다시 시작했습니다
transfer-note-resumed = { $size }부터 재개
transfer-status-queued =
    { $n ->
       *[other] 대기 순번 { $n }
    }
transfer-status-paused = 일시 정지됨
transfer-status-waiting = 파일이 이미 있습니다
transfer-note-skipped =
    { $n ->
       *[other] { $n }개 건너뜀
    }
transfer-status-failed-part = { $reason } · { $size } 전송됨
transfer-eta = 약 { $time } 남음
transfer-about = 약 { $time }
transfer-section-running = 진행 중
transfer-section-queued = 대기 중
transfer-section-failed = 실패
transfer-section-done = 완료
transfer-status-preparing = 폴더 읽는 중
transfer-folder-name =
    { $n ->
       *[other] { $name }/ (파일 { $n }개)
    }
transfer-files-failed =
    { $n ->
       *[other] 파일 { $n }개 실패 — { $reason }
    }
transfer-summary-count =
    { $n ->
       *[other] { $n }개 진행 중
    }
transfer-send-stopped = 업로드가 완료되지 않았습니다
transfer-edit-stopped = 다운로드가 완료되지 않았습니다
transfer-edit-failed = “{ $name }” 재업로드 실패 — { $reason }
transfer-edit-changed = 호스트의 “{ $name }”이(가) 변경되었을 수 있습니다. Rokan으로 돌아가 덮어쓰거나 건너뛰세요.
transfer-send-no-dir = 호스트에 비공개 디렉터리를 만들 수 없습니다
transfer-send-disconnected = 세션이 끊겼습니다. 업로드하려면 다시 연결하세요
transfer-send-route-changed = 세션을 연 후 호스트 설정이 변경되었습니다. 다시 연결해 업로드하세요
document-changed = 호스트의 파일이 변경되었습니다. 아직 저장되지 않았습니다
document-save-failed = 저장하지 못했습니다: { $reason }
document-reload = 다시 불러오기
document-read-only = 쓰기 권한이 없어 읽기 전용으로 열었습니다
document-read-only-encoding = { $encoding }(으)로 저장하면 기존 내용이 바뀌므로 읽기 전용으로 열었습니다
document-unencodable = { $encoding }(으)로 표현할 수 없는 문자가 있습니다
document-binary = 텍스트로 표시할 수 없습니다
document-binary-size = 바이너리 파일 · { $size }
document-loading = 불러오는 중 { $percent }% · { $loaded } / { $size }
document-saving = 저장하는 중 { $percent }% · { $sent } / { $size }
document-position = { $percent }% · { $at } / { $size }
document-cursor = { $line }행 { $column }열
document-wrap = 자동 줄바꿈
document-mixed = 혼합
document-plain = 일반 텍스트
document-unsaved = 저장 안 됨
document-close-title = “{ $name }”의 변경 사항을 저장할까요?
document-close-note = 저장하지 않으면 변경 사항이 사라집니다.
document-discard = 저장 안 함
document-find = 찾기
document-replace-with = 바꿀 내용
document-replace-all = 모두 바꾸기
document-goto = 이동
document-goto-placeholder = 행 번호 또는 백분율
document-goto-invalid = 행 번호 또는 0–100%를 입력하세요
document-find-line = 찾을 내용에는 줄바꿈을 넣을 수 없습니다
document-shrunk = 호스트의 파일이 짧아졌거나 교체되었습니다
monitor-info-unavailable = 이 호스트의 구성을 새로 고칠 수 없습니다.
monitor-info-model = 모델
monitor-info-frequency = 기본 주파수
monitor-info-memory = 전체 메모리
monitor-info-swap = 전체 스왑
monitor-info-device = 기기
monitor-info-os = 운영 체제
monitor-info-kernel = 커널
monitor-info-arch = 아키텍처
monitor-info-virtualization = 가상화
monitor-info-bare-metal = 물리 머신
monitor-info-macos-vm = macOS 가상 머신
monitor-info-unknown = 알 수 없음
monitor-info-yes = 예
monitor-info-no = 아니요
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
       *[other] CPU 사용률이 1분 동안 { $limit }%를 초과했습니다
    }
monitor-alert-memory =
    { $limit ->
       *[other] 메모리 사용률이 1분 동안 { $limit }%를 초과했습니다
    }
monitor-alert-disk =
    { $percent ->
       *[other] { $path } 사용률 { $percent }%
    }
monitor-alert-disk-full = 디스크 사용률이 경고 기준을 초과했습니다
monitor-status-starting = 읽는 중…
monitor-status-slow = 5초마다
monitor-status-paused = 일시 정지됨 — 호스트 세션 한도 도달
monitor-status-unsupported = 이 호스트에서 지원되지 않음
monitor-status-needs-agent = 이 Mac의 리소스를 모니터링하려면 에이전트를 설치하세요
monitor-needs-agent-detail = 에이전트는 리소스 사용량, 프로세스 목록 및 시스템 정보를 제공합니다.
monitor-latency =
    { $ms ->
       *[other] { $ms } ms
    }
monitor-agent-unsupported-system = 에이전트가 아직 이 시스템을 지원하지 않습니다.
monitor-agent-absent = 이 호스트에 경량 에이전트를 설치하면 연결이 끊겨도 하루 동안의 기록이 유지됩니다.
monitor-agent-authorizing = 이 계정에 권한 부여 중…
monitor-agent-installing = 에이전트 설치 중…
ui-system-agent = 에이전트
monitor-agent-active = 실행 중
monitor-agent-version = 실행 중 · { $version }
monitor-agent-running = 에이전트가 실행 중입니다.
monitor-agent-removing = 에이전트 제거 중…
monitor-agent-root-note = 에이전트는 root 권한으로 실행됩니다.
monitor-agent-upgrading = 에이전트 업데이트 중…
monitor-agent-stopped = 에이전트가 실행 중이 아닙니다.
monitor-agent-denied = 이 계정에는 아직 에이전트 사용 권한이 없습니다.
monitor-agent-app-outdated = 호스트의 에이전트가 더 최신 버전입니다. Rokan을 업데이트하세요.
monitor-agent-no-init = 이 호스트는 systemd를 사용하지 않아 에이전트를 설치할 수 없습니다.
monitor-agent-fail-root = 설치하려면 root 권한이 필요합니다. root로 로그인하거나 이 계정에 sudo를 설정하세요.
monitor-agent-fail-password = sudo 비밀번호가 틀렸습니다.
monitor-agent-fail-sudoer = { $user } 계정은 sudoers에 없어 root 권한을 얻을 수 없습니다.
monitor-agent-fail-tty = 이 호스트에서 sudo를 실행하려면 터미널이 필요합니다. root로 로그인해 설치하세요.
monitor-agent-fail-foreign = 이 호스트에 Rokan이 만들지 않은 같은 이름의 시작 항목이 있습니다.
monitor-agent-fail-start = 에이전트를 설치했지만 시작하지 못했습니다.
monitor-agent-fail-older = 이 호스트의 에이전트가 더 최신 버전이라 그대로 두었습니다.
monitor-agent-reinstall = 다시 설치
monitor-agent-authorize = 이 계정에 권한 부여
monitor-agent-retry = 다시 시도
prompt-sudo-title = 관리자 권한 필요
prompt-sudo-install = { $host }에 에이전트를 설치하려면 root 권한이 필요합니다. { $user } 계정의 sudo 비밀번호를 입력하세요.
prompt-sudo-authorize = 이 계정에 { $host } 에이전트 사용 권한을 부여하려면 root 권한이 필요합니다. { $user } 계정의 sudo 비밀번호를 입력하세요.
prompt-sudo-uninstall = { $host }에서 에이전트를 제거하려면 root 권한이 필요합니다. { $user } 계정의 sudo 비밀번호를 입력하세요.
prompt-sudo-note = 비밀번호는 이번 작업에만 사용되며 저장되지 않습니다.
prompt-sudo-wrong = 비밀번호가 틀렸습니다. 다시 입력하세요.
agent-uninstall-title = 에이전트를 제거하시겠습니까?
agent-uninstall-body = { $host }에서 에이전트와 모니터링 기록이 삭제됩니다. 이 계정으로 유지 중인 세션이 종료됩니다.
agent-uninstall-others =
    { $count ->
       *[other] 이 호스트에서 에이전트를 사용하는 다른 계정 { $count }개도 접근 권한을 잃습니다.
    }
monitor-agent-busy = 에이전트 사용 중입니다. 작업이 끝나면 다시 시도하세요.
monitor-agent-changed = 연결이 변경되었습니다. 다시 확인하세요.
monitor-agent-pending-firewall = 방화벽 변경 확인 대기 중에는 에이전트를 교체하거나 제거할 수 없습니다.
monitor-agent-failed-upload = 에이전트를 호스트에 복사하지 못했습니다.
monitor-agent-failed-checksum = 호스트의 복사본이 일치하지 않습니다.
monitor-agent-failed-execute = 이 호스트에서 에이전트를 설치하거나 실행할 수 없습니다.
monitor-agent-failed-stop = 실행 중인 에이전트가 중지되지 않았습니다.
monitor-agent-failed-remove = 에이전트 파일을 삭제하지 못했습니다.
monitor-agent-failed-paused = 호스트가 추가 채널을 거부했습니다. 나중에 다시 시도하세요.
monitor-agent-failed-other = 에이전트를 변경하지 못했습니다.
monitor-agent-failed-locked = Rokan이 잠겨 있습니다.
monitor-agent-uninstall-action = 제거
processes-status-off = 리소스 모니터링 꺼짐
processes-status-waiting = 연결 대기 중
processes-status-loading = 프로세스 불러오는 중…
processes-status-paused = 일시 정지됨 — 호스트 세션 한도 도달
processes-status-unsupported = 이 호스트의 프로세스를 나열할 수 없습니다
processes-status-needs-agent = 이 Mac의 프로세스를 보려면 에이전트를 설치하세요
processes-too-many = 프로세스가 너무 많아 표시할 수 없습니다
processes-row-gone = 목록에 이 프로세스가 없습니다
processes-row-busy = 이 프로세스에 신호를 보내는 중입니다
processes-denied = 호스트가 프로세스 종료를 거부했습니다
processes-changed = 목록에 있는 프로세스와 다릅니다
processes-foreign = 이 호스트에서는 프로세스를 종료할 수 없습니다
processes-unknown = 신호 전송 여부를 알 수 없습니다
processes-confirm-end = “{ $name }”을(를) 종료하시겠습니까?
processes-confirm-kill = “{ $name }”을(를) 강제 종료하시겠습니까?
processes-confirm-end-note =
    { $pid ->
       *[other] PID { $pid }, 사용자 { $user }. 종료를 요청합니다(TERM). 프로세스가 종료 전에 정리 작업을 할 수 있습니다.
    }
processes-confirm-kill-note =
    { $pid ->
       *[other] PID { $pid }, 사용자 { $user }. 즉시 종료합니다(KILL). 저장하지 않은 데이터는 사라집니다.
    }
processes-state-running = 실행 중
processes-state-sleeping = 대기 중
processes-state-disk = 디스크 대기
processes-state-stopped = 중지됨
processes-state-traced = 추적 중
processes-state-zombie = 좀비
processes-state-idle = 유휴
processes-column-name = 이름
processes-column-pid = PID
processes-column-user = 사용자
processes-column-cpu = CPU
processes-column-memory = 메모리
processes-column-threads = 스레드
processes-column-state = 상태
processes-column-command = 명령줄
transfers-column-direction = 방향
transfers-column-name = 이름
transfers-column-host = 호스트
transfers-column-from = 원격 폴더
transfers-column-to = 로컬 폴더
transfers-column-size = 크기
transfers-column-progress = 상태
transfers-column-speed = 속도
transfers-column-actions = 작업

incomplete-unsupported-option =
    { $line ->
       *[other] { $option } 미지원({ $file }:{ $line })
    }
incomplete-unknown-option =
    { $line ->
       *[other] 알 수 없는 옵션 { $option } ({ $file }:{ $line })
    }
incomplete-unsupported-match =
    { $line ->
       *[other] Match { $criterion } 미지원({ $file }:{ $line })
    }
incomplete-bad-line =
    { $line ->
       *[other] 줄 분석 실패({ $file }:{ $line })
    }
incomplete-include-failed =
    { $line ->
       *[other] Include 실패({ $file }:{ $line })
    }
incomplete-unresolved-token = { $option }에서 { $token } 확장 불가
incomplete-invalid-value = 잘못된 값 — { $field }
incomplete-unknown-field = 알 수 없는 필드 { $field }
incomplete-nested-jump = 점프 호스트 { $hop }에 자체 점프 호스트가 있습니다
incomplete-jump-not-imported = 점프 호스트 { $hop } 가져오지 않음
incomplete-missing-user = 사용자 이름이 없습니다
incomplete-no-auth-method = 인증 방식이 없습니다
incomplete-key-unusable =
    개인 키 “{ $path }” — { $problem ->
        [missing] 찾을 수 없음
        [unreadable] 읽을 수 없음
        [too_large] 크기 초과
        [format] 알 수 없는 형식
        [unsupported] 지원되지 않는 유형
        [certificate] 개인 키가 아닌 인증서임
        [needs_passphrase] 암호 문구 필요
        [bad_passphrase] 잘못된 암호 문구
        [too_many_rounds] 암호화 반복 횟수 초과
        [skipped] 가져오지 않음
       *[changed] 미리 보기 후 변경됨
    }
incomplete-key-not-found = 보관함에 지문이 { $fingerprint }인 키가 없습니다
incomplete-key-auth-unsupported = 개인 키 인증을 가져오지 않았습니다. 키를 직접 연결하세요
incomplete-proxy-unsupported = 지원되지 않는 프록시 유형

import-row-action-invalid = 이 행에는 사용할 수 없는 작업입니다
import-key-fixed = 키를 선택할 수 없습니다
import-stale-reloaded = 오래된 미리 보기를 다시 불러왔습니다
import-password-failed = 복호화할 수 없어 비밀번호를 가져오지 않았습니다
import-reason-unavailable = 이유 알 수 없음
import-duplicate-existing = { $name } 중복
import-duplicate-batch = 이번 가져오기에서 { $name } 중복
import-auth-key-file = 개인 키 { $file }
import-duplicate-shared = { $others } 항목과 마찬가지로 { $name } 중복입니다. 하나만 덮어쓸 수 있습니다
import-change-jump = 점프 호스트가 다릅니다
import-change-proxy = 프록시가 다릅니다
import-change-auth = 인증 방식이 다릅니다
import-key-in-vault = 보관함에 있음
import-key-importable = 가져오기 가능
import-key-problem =
    { $problem ->
        [missing] 찾을 수 없음
        [unreadable] 읽을 수 없음
        [too_large] 크기 초과
        [format] 알 수 없는 형식
        [unsupported] 지원되지 않는 유형
        [certificate] 개인 키가 아닌 인증서임
        [needs_passphrase] 암호 문구 필요
        [bad_passphrase] 잘못된 암호 문구
        [too_many_rounds] 암호화 반복 횟수 초과
        [skipped] 가져오지 않음
       *[changed] 미리 보기 후 변경됨
    }
import-skip-no-host = 호스트가 없습니다
import-skip-trashed = 휴지통에 있음
import-skip-not-ssh = SSH 호스트가 아님
import-skip-invalid-host = 잘못된 호스트
import-skip-invalid-row = 잘못된 행

prompt-not-current = 대기열 첫 번째 요청이 아닙니다
prompt-answer-count = 응답 수가 요청과 일치하지 않습니다

session-local = 로컬
session-not-found = 세션을 찾을 수 없습니다
session-tab-not-found = 탭을 찾을 수 없습니다
session-pane-not-found = 창을 찾을 수 없습니다
session-ratio-invalid = 분할 비율은 유한한 수여야 합니다
session-not-reconnectable = 세션에 다시 연결할 수 없습니다
session-disconnect-server = 서버에서 연결 종료
session-disconnect-keepalive = 연결 유지 시간 초과
session-disconnect-io = 네트워크 오류
session-disconnect-local = 로컬에서 연결 종료
session-status-connecting = 연결 중
session-status-connected = 연결됨
session-status-disconnected = 연결 끊김 · { $reason }
session-status-reconnecting =
    { $secs ->
       *[other] { $secs }초 후 재연결 · { $attempt }번째 시도
    }
session-status-failed = 실패 · { $message }
session-status-agent-removed = 세션 종료 — 에이전트 제거됨
session-status-exited =
    { $code ->
       *[other] 종료 · 코드 { $code }
    }
session-status-exited-unknown = 종료됨
session-notice-bell = 벨
session-notice-local = 로컬 터미널
ui-session-agent-forwarding-refused = 서버가 로컬 ssh-agent 포워딩을 거부했습니다.
session-keep-no-agent = 호스트에 Rokan 에이전트가 없어 세션을 유지할 수 없습니다.
session-keep-version = 호스트 에이전트가 이 Rokan 버전과 맞지 않아 세션을 유지할 수 없습니다.
session-keep-failed = 호스트의 Rokan 에이전트가 세션을 시작하지 못해 유지할 수 없습니다.
session-keep-encoding = 호스트 인코딩 설정이 UTF-8이 아니므로 세션을 유지할 수 없습니다.
ui-session-keep-ready = 호스트에 Rokan 에이전트가 설치되어 있습니다. 지금부터 여는 터미널은 유지됩니다.
session-end-title = 이 세션을 종료하시겠습니까?
session-end-message = { $host }에서 유지 중인 세션과 그 안의 프로그램이 종료됩니다.
session-end-action = 세션 종료
session-end-failed = 세션 종료에 실패했습니다.
session-reconnected-note = ── { $lost } 연결 끊김, { $back } 다시 연결됨 ──

command-control-characters = 명령 모음에는 줄 바꿈이나 제어 문자를 사용할 수 없습니다.
command-not-found = 이 기록은 더 이상 존재하지 않습니다
search-command-detail = 명령 기록
search-file-detail = { $host } · { $path }

forward-not-found = 이 포워딩 또는 호스트가 더 이상 존재하지 않습니다
forward-reconnect-lost = 연결이 끊겨 다시 연결하는 중
forward-reconnecting =
    { $secs ->
       *[other] { $secs }초 후 재연결 · { $attempt }번째 시도
    }
forward-status-stopped = 중지됨
forward-status-starting = 시작 중
forward-status-running =
    { $open ->
       *[other] 연결 { $open }개 · { $traffic }
    }
forward-speed = ↓ { $received } ↑ { $sent }
forward-target-dynamic = 클라이언트에서 지정
forward-target-local = 로컬 { $address }
forward-event-created = 생성됨
forward-event-enabled = 활성화됨
forward-event-enabled-auto = 활성화됨 · { $host } 연동
forward-event-disabled = 비활성화됨
forward-event-failed = 실패 · { $reason }
forward-start-failed = { $name } — { $reason }
forwards-start-failed = 포워딩 “{ $names }” 시작 실패
forwards-section =
    { $n ->
       *[other] { $group } { $n }
    }
forwards-column-name = 이름
forwards-column-kind = 유형
forwards-column-listen = 수신 주소
forwards-column-target = 대상 주소
forwards-column-host = 호스트
forwards-column-status = 상태
forward-invalid-port = 잘못된 수신 포트
forward-invalid-target-port = 잘못된 대상 포트
forward-invalid-target = 잘못된 대상 호스트
forward-invalid-bind = 잘못된 수신 주소
forward-invalid-host = 선택한 호스트 없음
forward-preview-local = 로컬 { $listen } 연결을 { $host } 경유로 { $target }에 전달합니다
forward-preview-remote = { $host }의 { $listen } 연결을 로컬 { $target }에 전달합니다
forward-preview-dynamic = 로컬 SOCKS5 프록시 { $listen } 연결은 { $host }을(를) 통해 나갑니다

host-key-issue-stale = 호스트 키 정보가 오래되었습니다
host-key-no-action = 이 호스트 키에 가능한 작업이 없습니다
host-key-state-trusted = 신뢰함
host-key-state-unknown = 알 수 없음
host-key-state-mismatch = 기존 호스트 키와 일치하지 않습니다
host-key-state-revoked = 철회됨
host-key-state-cert-authority = @cert-authority 항목만 해당
host-key-state-file-missing = { $file } 없음
host-key-state-file-unreadable = { $file }을(를) 읽을 수 없습니다
host-key-state-unparsed = { $file }에서 이 호스트의 항목을 읽을 수 없습니다
host-key-resolving = 호스트 키 확인 중

ui-action-toggle-sidebar = 사이드바 표시 전환
ui-action-toggle-bottom-panel = 하단 패널 표시 전환
ui-action-toggle-right-panel = 오른쪽 패널 표시 전환
ui-action-zoom-in = 확대
ui-action-zoom-out = 축소
ui-action-end-session = 세션 종료
ui-action-zoom-reset = 실제 크기
ui-action-terminal-zoom-in = 글자 크기 늘리기
ui-action-terminal-zoom-out = 글자 크기 줄이기
ui-action-terminal-zoom-reset = 기본 글자 크기
ui-action-previous-prompt = 이전 프롬프트로 이동
ui-action-next-prompt = 다음 프롬프트로 이동
ui-action-new-local-terminal = 새 로컬 터미널
ui-action-close-tab = 탭 닫기
ui-action-next-tab = 다음 탭
ui-action-previous-tab = 이전 탭
ui-action-find = 찾기
ui-action-global-search = 검색
ui-action-split-right = 오른쪽으로 분할
ui-action-split-down = 아래로 분할
ui-action-expand-pane = 창 확대 또는 복원
ui-action-close-pane = 창 닫기
ui-action-move-pane-left = 창을 왼쪽으로 이동
ui-action-move-pane-right = 창을 오른쪽으로 이동
ui-action-move-pane-up = 창을 위로 이동
ui-action-move-pane-down = 창을 아래로 이동
ui-action-move-pane-to-new-tab = 창을 새 탭으로 이동
ui-action-focus-next-pane = 다음 창
ui-action-focus-previous-pane = 이전 창
ui-action-focus-command-bar = 명령 모음에 초점 맞추기
ui-action-settings = 설정…
ui-action-lock = Rokan 잠금
ui-nav-more = 더 많은 페이지
ui-nav-overview = 개요
ui-nav-terminal = 터미널
ui-nav-transfers = 전송
ui-nav-forwards = 포트 포워딩
ui-nav-containers = 컨테이너
ui-nav-manage = 관리
ui-nav-ai = AI
ui-nav-settings = 설정
ui-settings-search = 설정 검색
ui-empty-overview = 호스트 없음
ui-empty-terminal = 세션 없음
ui-empty-terminal-hint = 개요 또는 검색에서 호스트에 연결하거나 로컬 터미널을 여세요
ui-in-progress = 진행 중
ui-failed = 실패
ui-state-succeeded = 완료
ui-menu-app-about = Rokan 정보
ui-menu-app-hide = Rokan 가리기
ui-menu-app-hide-others = 기타 가리기
ui-menu-app-show-all = 모두 보기
ui-menu-app-quit = Rokan 종료
ui-menu-edit = 편집
ui-menu-view = 보기
ui-menu-window = 윈도우
ui-menu-undo = 실행 취소
ui-menu-redo = 실행 복귀
ui-menu-cut = 오려두기
ui-menu-copy = 복사
ui-menu-paste = 붙여넣기
ui-menu-select-all = 모두 선택
ui-menu-minimize = 최소화
ui-window-maximize = 최대화
ui-window-restore = 이전 크기로 복원
ui-menu-zoom = 확대/축소
ui-menu-bring-all-to-front = 모두 앞으로 가져오기
ui-boot-starting = 시작 중
ui-boot-denied-title = Rokan에 키체인 접근 권한이 필요합니다
    .windows = Rokan이 Windows 자격 증명 관리자에 접근해야 합니다
    .linux = Rokan이 시스템 키링에 접근해야 합니다
ui-boot-denied-note = Rokan은 시작할 때마다 macOS 키체인에서 마스터 키를 읽습니다. 접근 요청이 거부되었거나 닫혔습니다.
    .linux = 마스터 키는 시스템 키링에 저장되며 시작할 때마다 읽습니다. 이번 잠금 해제 요청이 거부되었거나 닫혔습니다.
ui-boot-denied-retry = 다시 시도를 클릭하면 macOS 요청이 다시 표시됩니다.
    .linux = 다시 시도하면 키링 잠금 해제를 다시 요청합니다.
ui-boot-denied-allow = macOS 요청 창에 Mac 로그인 비밀번호를 입력하고 ‘항상 허용’을 클릭하세요. Rokan을 업데이트하기 전까지 macOS가 다시 묻지 않습니다.
    .linux = 표시된 창에 키링 비밀번호를 입력하세요. 보통 이 컴퓨터의 로그인 비밀번호와 같습니다.
ui-boot-waiting-note = Rokan은 시작할 때마다 macOS 키체인에서 마스터 키를 읽습니다. Rokan을 업데이트한 뒤에는 macOS가 접근 허용을 다시 요청할 수 있습니다.
    .windows = 마스터 키는 Windows 자격 증명 관리자에 저장되며 시작할 때마다 읽습니다. 이번에는 평소보다 오래 걸리고 있습니다.
    .linux = 마스터 키는 시스템 키링에 저장되며 시작할 때마다 읽습니다. 키링이 잠겨 있으면 시스템이 비밀번호를 요청합니다.
ui-boot-unavailable-title = 키체인을 읽을 수 없습니다
    .windows = Windows 자격 증명 관리자를 읽을 수 없습니다
    .linux = 시스템 키링을 읽을 수 없음
ui-boot-unavailable-note = 일시적으로 macOS 키체인을 사용할 수 없습니다. 로그인 키체인이 잠겼거나 키체인 파일에 문제가 있을 수 있습니다.
    .windows = Windows 자격 증명 관리자를 일시적으로 사용할 수 없습니다.
    .linux = 마스터 키는 시스템 키 서비스에 저장되어 있으나, 서비스가 실행 중이 아니거나 설치되어 있지 않거나 일시적으로 사용할 수 없습니다. 저장된 데이터에는 영향이 없습니다.
ui-boot-unavailable-unlock = 키체인 접근에서 로그인 키체인을 잠금 해제한 뒤 다시 시도를 클릭하세요.
    .windows = 자격 증명 관리자에서 Windows 자격 증명에 액세스할 수 있는지 확인한 뒤 다시 시도를 클릭하세요.
    .linux = 키 서비스를 제거했다면 gnome-keyring 패키지(KDE는 KWallet)를 다시 설치한 후 다시 시도하세요.
ui-boot-unavailable-restart = 계속 읽을 수 없으면 Mac을 재시동하고 Rokan을 다시 여세요.
    .windows = 계속 읽을 수 없으면 PC를 재시동하고 Rokan을 다시 여세요.
    .linux = 그래도 읽을 수 없으면 데스크톱에 다시 로그인한 후 Rokan을 여세요.
ui-boot-system-code =
    { $code ->
       *[other] 시스템 반환 코드 { $code }
    }
ui-boot-missing-title = 키체인에 마스터 키가 없습니다
    .windows = Windows 자격 증명 관리자에 마스터 키가 없습니다
    .linux = 시스템 키링에 마스터 키가 없습니다
ui-boot-missing-note = 이 키가 없으면 Rokan은 저장된 비밀번호와 개인 키를 읽을 수 없습니다. 백업에서 복원하거나 백업이 없으면 보관함을 재설정하세요.
ui-boot-missing-restore = 복원하려면 내보낸 백업 파일이나 클라우드 백업을 선택하세요.
ui-boot-missing-reset = 재설정하면 기존 보관함은 다른 이름으로 보존되고 호스트와 그룹은 유지됩니다. 저장된 비밀번호와 개인 키는 다시 입력해야 합니다.
ui-boot-recover-note = 복구 키로 저장된 비밀번호와 개인 키를 복구하고 마스터 키를 키체인에 다시 넣습니다.
    .windows = 복구 키로 저장된 비밀번호와 개인 키를 복구하고 마스터 키를 Windows 자격 증명 관리자에 다시 넣습니다.
    .linux = 복구 키로 저장된 비밀번호와 개인 키를 복구하고 마스터 키를 시스템 키링에 다시 넣습니다.
ui-boot-repeat-password = 새 비밀번호 확인
ui-boot-password-title = 잠금 비밀번호 설정
ui-boot-password-note = 이 컴퓨터에는 시스템 키 서비스가 없어 마스터 키를 이 비밀번호로 암호화하여 저장합니다. 시작할 때마다 입력해야 합니다. 잊어버리면 복구 키만 사용할 수 있습니다.
ui-boot-password-set = 비밀번호 설정
ui-boot-password-required = 이 컴퓨터에는 시스템 키 서비스가 없습니다. 마스터 키를 암호화하여 저장할 새 잠금 비밀번호를 설정하세요.
ui-boot-reset = 재설정…
ui-boot-running-title = Rokan이 이미 실행 중입니다
ui-boot-running-note = 다른 Rokan이 이 데이터 디렉터리를 사용 중입니다. 한 번에 하나만 사용할 수 있습니다. 다른 Rokan을 종료하고 다시 시도를 클릭하세요.
ui-boot-restart-note = 이전 마스터 키 변경이 중단되었습니다. Rokan을 다시 열어 완료하세요. 저장된 로그인 정보에는 영향이 없습니다.
ui-boot-failed-title = Rokan을 시작할 수 없습니다
ui-boot-failed-retry = 다시 시도를 클릭하세요.
ui-boot-failed-contact = Rokan을 계속 시작할 수 없으면 위 오류 메시지를 hello@rokan.dev로 보내세요.
ui-retry = 다시 시도
ui-quit = 종료
ui-reset = 재설정
ui-reset-confirm-title = 보관함 재설정
ui-lock-title = Rokan 잠김
ui-lock-password = 잠금 비밀번호
ui-lock-unlock = 잠금 해제
ui-lock-forgot = 복구 키로 잠금 해제…
ui-lock-waiting-n =
    { $n ->
       *[other] Rokan 잠금 중 연결 { $n }개가 끊겼습니다. 잠금 해제 후 자동으로 다시 연결됩니다.
    }
ui-lock-reset-title = 잠금 비밀번호 재설정
ui-lock-recovery-words = 복구 키(24단어)
ui-lock-read-file = 파일에서 읽기…
ui-lock-new-password = 새 비밀번호
ui-lock-repeat-password = 새 비밀번호 확인
ui-lock-reset = 비밀번호 재설정 및 잠금 해제
ui-lock-back = 뒤로
ui-lock-password-empty = 새 비밀번호를 입력하세요.
ui-lock-password-mismatch = 비밀번호가 일치하지 않습니다.
ui-settings-security = 보안
ui-security-password = 잠금 비밀번호
ui-security-password-set = 비밀번호 설정…
ui-security-password-change = 비밀번호 변경…
ui-security-password-remove = 비밀번호 제거…
ui-security-set-title = 잠금 비밀번호 설정
ui-security-change-title = 잠금 비밀번호 변경
ui-security-remove-title = 잠금 비밀번호 제거
ui-security-set-confirm = 비밀번호 설정
ui-security-change-confirm = 비밀번호 변경
ui-security-remove-confirm = 비밀번호 제거
ui-security-current-password = 현재 비밀번호
ui-security-password-empty = 비밀번호를 입력하세요.
ui-security-show-recovery-first = 먼저 복구 키 보기…
ui-security-idle = 유휴 시 잠금
ui-security-idle-never = 안 함
ui-security-idle-minutes-n =
    { $n ->
       *[other] { $n }분 후
    }
ui-security-sleep = Mac 잠자기 또는 화면 잠금 시 잠금
    .windows = PC 절전 모드 또는 화면 잠금 시 잠금
    .linux = 컴퓨터 절전 모드 또는 화면 잠금 시 잠금
ui-security-set-password-first = 잠금 비밀번호 필요
ui-security-recovery = 복구 키
ui-security-recovery-saved = 백업됨
ui-security-recovery-unsaved = 아직 백업 안 됨
ui-security-recovery-show = 복구 키 보기…
ui-recovery-title = 복구 키
ui-recovery-password = 복구 키를 보려면 잠금 비밀번호를 입력하세요.
ui-recovery-reveal = 표시
ui-recovery-intro = 24단어를 적거나 파일로 저장해 안전하게 보관하세요. 잊어버린 잠금 비밀번호를 재설정하거나 키체인에서 마스터 키가 사라졌을 때 저장된 로그인 정보를 복구할 수 있습니다. 이 단어를 아는 사람은 누구나 저장된 로그인 정보를 읽을 수 있습니다.
    .windows = 24단어를 적거나 파일로 저장해 안전하게 보관하세요. 잊어버린 잠금 비밀번호를 재설정하거나 Windows 자격 증명 관리자에서 마스터 키가 사라졌을 때 저장된 로그인 정보를 복구할 수 있습니다. 이 단어를 아는 사람은 누구나 저장된 로그인 정보를 읽을 수 있습니다.
    .linux = 24단어를 적거나 파일로 저장해 안전하게 보관하세요. 잊어버린 잠금 비밀번호를 재설정하거나 마스터 키가 사라졌을 때 저장된 로그인 정보를 복구할 수 있습니다. 이 단어를 아는 사람은 누구나 저장된 로그인 정보를 읽을 수 있습니다.
ui-recovery-not-wallet = 암호화폐 지갑의 시드 문구가 아닙니다.
ui-recovery-word-n =
    { $n ->
       *[other] { $n }번째 단어
    }
ui-recovery-qr = 복구 키 QR 코드
ui-recovery-save = 파일로 저장…
ui-recovery-saved = 저장 확인
ui-recovery-close = 닫기
ui-boot-recover = 복구
ui-boot-recover-password = 새 잠금 비밀번호(선택 사항)
ui-settings-import-backup = 가져오기 및 백업
ui-settings-layout = 레이아웃
ui-settings-layout-panels = 패널 배치
ui-settings-layout-hint = 페이지마다 별도로 저장됨
ui-settings-layout-reset = 기본 배치 복원
ui-auto-collapse = 좁은 윈도우에서 패널 자동 접기
ui-security-lock-now = 지금 잠금
ui-security-lock = 잠금
ui-security-password-on = 활성화됨
ui-security-password-kept = 켜짐. 이 컴퓨터에는 시스템 키 서비스가 없고 마스터 키가 이 비밀번호로 암호화되어 저장되므로 제거할 수 없습니다.
ui-security-password-off = 설정 안 됨
ui-security-auto-lock = 자동 잠금
ui-security-auto-lock-unavailable = 자동 잠금을 사용할 수 없습니다. 수동으로 잠그세요.
ui-security-while-locked = 잠금 중
ui-security-locked-work = 세션, 포트 포워딩 및 파일 전송
ui-security-locked-work-hint = 내용 가리기
ui-security-locked-work-state = 계속 실행
ui-security-locked-notices = 알림 내용
ui-security-locked-notices-state = 숨김
ui-backup-export = 백업 내보내기
ui-backup-export-hint = 호스트, 키, 로그인 정보, 호스트 신뢰 기록, 명령 기록 및 설정을 하나의 암호화된 파일에 저장합니다.
ui-backup-export-open = 백업 내보내기…
ui-backup-export-title = 백업 내보내기
ui-backup-export-note = 이 컴퓨터의 Rokan 또는 현재 복구 키로만 파일을 열 수 있습니다. 다른 컴퓨터에서 열려면 복구 키가 필요합니다.
ui-backup-export-password = 백업을 내보내려면 잠금 비밀번호를 입력하세요.
ui-backup-export-confirm = 내보내기…
ui-backup-exported = 백업을 저장했습니다.
ui-backup-restore = 백업에서 복원
ui-backup-restore-open = 백업 파일에서 복원…
ui-backup-restore-title = 백업에서 복원
ui-backup-checking = 백업 확인 중…
ui-backup-restore-password = 이 컴퓨터의 Rokan에서 만든 백업입니다. 열려면 잠금 비밀번호를 입력하세요.
ui-backup-restore-words = 다른 복구 키로 만든 백업입니다. 해당 복구 키를 입력해 여세요.
ui-backup-created = 백업 생성 시각 { $time }. 모든 세션 연결이 끊기고 Rokan이 종료됩니다. 다시 열면 복원이 완료됩니다.
ui-backup-restore-archive = 현재 데이터는 데이터 폴더에 보관 파일로 저장됩니다.
ui-backup-restore-archive-key = 보관한 데이터는 원래 복구 키로만 열 수 있습니다.
ui-backup-restore-no-password = 복원 후 잠금 비밀번호가 없습니다. 다시 설정할 수 있습니다.
ui-backup-restore-locked = Rokan이 잠긴 상태로 열립니다. 현재 잠금 비밀번호로 잠금을 해제하세요.
ui-backup-restore-confirm = 복원
ui-backup-pending-title = 복원 준비 완료
ui-backup-pending-note = Rokan을 종료하고 다시 열어 복원을 완료하세요. 모든 연결이 끊깁니다.
ui-backup-pending-cancel = 복원 취소
ui-backup-pending-quit = Rokan 종료
ui-notice-locked-title = Rokan
ui-notice-locked-body = 새 알림 1개
ui-notice-transfers-done =
    { $done ->
       *[other] { $done }개 완료
    }
ui-notice-transfers-done-failed =
    { $done ->
       *[other] { $done }개 완료, { $failed }개 실패
    }
ui-diagnostics = 진단
ui-log-verbose = 상세 로깅
ui-log-verbose-hint = 문제 재현을 위해 프로토콜 세부 정보를 기록합니다. 다음 실행 시 꺼집니다.
ui-log-title = 진단 로그
ui-log-hint = 비밀번호, 키 및 터미널 내용은 기록하지 않습니다
ui-log-export = 진단 로그 내보내기…
ui-log-export-title = 진단 로그 내보내기
ui-log-export-confirm = 내보내기
ui-log-redact = 호스트 이름, 주소 및 사용자 이름 가리기
ui-log-redact-hint = 다른 도메인 이름은 파일에 남을 수 있습니다. 보내기 전에 확인하세요.
ui-log-active = 상세 로깅 켜짐
ui-transfer-notice = 전송 완료
ui-cancel = 취소
ui-continue = 계속
ui-welcome-title = Rokan
ui-welcome-subtitle = 첫 실행 · 나중에 설정을 변경할 수 있습니다
ui-welcome-scale = 인터페이스 크기
ui-welcome-scale-hint = 터미널 글자 크기와 무관 · ⌘+ / ⌘−
    .windows = 터미널 글자 크기와 무관 · Ctrl+= / Ctrl+−
    .linux = 터미널 글자 크기와 무관 · Ctrl+= / Ctrl+−
ui-welcome-scale-default =
    { $percent ->
       *[other] { $percent } · 기본값
    }
ui-welcome-import-hint = 선택 사항
ui-welcome-import-ssh = OpenSSH 구성
ui-welcome-import-none = 찾을 수 없음
ui-welcome-import-open = 가져오기…
ui-welcome-import-source = { $source } 가져오기…
ui-welcome-start = 시작하기
ui-language = 언어
ui-language-system = 시스템 설정 따르기
ui-ui-scale = 인터페이스 배율
ui-sample-host = prod-web-01
ui-settings-general = 일반
ui-settings-immediate = 변경 사항이 즉시 적용됩니다
ui-settings-appearance = 모양
ui-settings-terminal = 터미널
ui-settings-monitor = 모니터링
ui-settings-shortcuts = 단축키
ui-settings-file-opener = 원격 파일 열기
ui-settings-file-opener-built-in = 내장 편집기
ui-settings-file-opener-external = 외부 편집기
ui-settings-editor = 외부 편집기
ui-settings-editor-hint = 파일 패널에서 원격 파일을 엽니다. 선택하지 않으면 시스템 기본 텍스트 편집기를 사용합니다.
    .windows = 선택한 편집기 또는 연결된 앱으로 원격 파일을 엽니다. 연결된 앱이 없으면 메모장을 사용합니다.
ui-settings-editor-default = 기본 텍스트 편집기
ui-settings-editor-choose = 선택…
ui-settings-editor-reset = 기본값 사용
ui-settings-auto-connect = 시작 시 자동 연결
ui-settings-auto-connect-hint = 시작 후 Rokan 에이전트가 있는 호스트에 백그라운드로 연결합니다. 터미널은 열지 않습니다.
ui-settings-launch = 마지막 터미널
ui-settings-launch-none = 복원 안 함
ui-settings-launch-restore = 복원
ui-settings-launch-at-login = 로그인 시 Rokan 실행
ui-settings-launch-at-login-hint = Windows에 로그인하면 기본 창을 표시하지 않고 백그라운드에서 실행합니다.
    .linux = 로그인하면 백그라운드에서 시작하고 트레이 아이콘만 표시합니다. 시스템 트레이가 없으면 평소처럼 기본 창을 엽니다.
ui-theme = 테마
ui-theme-invalid = 잘못됨
ui-ui-scale-hint = 터미널 글자 크기에 영향 없음
ui-density = 목록 밀도
ui-density-compact = 좁게
ui-density-standard = 표준
ui-theme-hint = 테마 파일 지원
ui-ui-font = 인터페이스 서체
ui-ui-font-system = 시스템 기본값
ui-reduce-motion = 동작 줄이기
ui-reduce-motion-hint = 전환 및 로딩 애니메이션 끄기
ui-reduce-motion-system = 시스템 설정 따르기
ui-reduce-motion-on = 활성화
ui-reduce-motion-off = 비활성화
ui-settings-font = 서체
ui-settings-behavior = 입력 및 클립보드
ui-terminal-font = 터미널 서체
ui-terminal-font-hint = 중국어, 일본어, 한국어에 시스템 서체 사용
ui-terminal-font-size = 터미널 글자 크기
ui-terminal-copy = 복사
ui-terminal-paste = 붙여넣기
ui-terminal-uploading = 호스트에 업로드 중…
ui-terminal-uploaded = 업로드 완료. 터미널이 변경되어 경로를 입력하지 않았습니다.
ui-terminal-insert-path = 경로 삽입
ui-link-confirm-title = 링크 열기
ui-link-open = 열기
ui-scrollback = 스크롤백 줄 수
ui-osc52-write = 원격 클립보드 쓰기
ui-option-as-meta = Option을 Meta 키로 사용
    .windows = Alt를 Meta 키로 사용
    .linux = Alt를 Meta 키로 사용
ui-shortcut-action = 동작
ui-shortcut-none = 없음
ui-shortcut-recording = 단축키 입력
ui-shortcut-conflict = { $key } 단축키가 “{ $actions }”와 충돌합니다
ui-shortcut-system = 시스템이나 다른 앱의 단축키가 먼저 작동할 수 있습니다
ui-shortcut-replace = 대치
ui-shortcut-reset = 기본값 복원
ui-shortcut-reset-all = 모두 기본값으로 복원
ui-local-terminal = 로컬 터미널
ui-notifications = 알림
ui-notifications-unread =
    { $n ->
       *[other] 읽지 않음 { $n }개
    }
ui-status-connected =
    { $n ->
       *[other] 연결됨 { $n } / { $total }
    }
ui-status-sessions =
    { $n ->
       *[other] 세션 { $n }
    }
ui-status-forwards =
    { $n ->
       *[other] 포워딩 { $n }
    }
ui-status-transfers =
    { $down ->
       *[other] 다운로드 { $down } · 업로드 { $up }
    }
ui-status-transfers-speed =
    { $down ->
       *[other] 다운로드 { $down } · 업로드 { $up } · { $speed }
    }
ui-close-tab = 탭 닫기
ui-duplicate-session = 세션 복제
ui-action-sync-input = 입력 동기화
ui-sync-input-help = 동기화를 중지할 때까지 수신 터미널의 모든 키 입력(비밀번호 포함)과 명령 모음에서 보낸 명령이 선택한 모든 세션에 전달됩니다.
ui-sync-receiving =
    { $n ->
        [0] 이 터미널만 동기화 입력 수신
       *[other] 이 터미널 외 { $n }개에서 동기화 입력 수신
    }
ui-sync-not-receiving = 이 터미널은 동기화 입력을 받지 않습니다
ui-sync-exclude = 수신 안 함
ui-sync-include = 수신
ui-sync-tab = 동기화 입력 수신 중
ui-action-command-bar = 명령 모음
ui-command-bar-placeholder = 명령 입력
ui-command-bar-placeholder-all =
    { $n ->
       *[other] 명령 입력 후 Return으로 터미널 { $n }개에 전송
    }
    .windows =
        { $n ->
           *[other] 명령 입력 후 Enter로 터미널 { $n }개에 전송
        }
    .linux =
        { $n ->
           *[other] 명령 입력 후 Enter로 터미널 { $n }개에 전송
        }
ui-command-bar-hint = 터미널의 현재 입력 위치에 줄을 삽입한 뒤 Return을 보냅니다. 공백으로 시작하는 줄은 기록에 남지 않습니다.
    .windows = 터미널의 현재 입력 위치에 줄을 삽입한 뒤 Enter를 보냅니다. 공백으로 시작하는 줄은 기록에 남지 않습니다.
    .linux = 터미널의 현재 입력 위치에 줄을 삽입한 뒤 Enter를 보냅니다. 공백으로 시작하는 줄은 기록에 남지 않습니다.
ui-command-none-sent = 전송할 연결된 터미널이 없습니다
ui-command-sent-partial =
    { $n ->
       *[other] 터미널 { $n }개만 수신했습니다
    }
ui-command-history = 명령 기록
ui-command-history-count =
    { $n ->
       *[other] { $n }
    }
ui-command-history-empty = 명령 모음에서 보낸 줄이 여기에 저장됩니다.
ui-command-history-clear = 기록 지우기
ui-command-history-clear-confirm = 전체 명령 기록을 삭제하시겠습니까? 되돌릴 수 없습니다.
ui-session-succeeded = 명령 성공
ui-session-failed = 명령 실패
ui-session-ended = 명령 종료
ui-session-interrupted = 연결 끊김
ui-session-kept-help = 호스트의 Rokan 에이전트가 유지합니다. 탭을 닫아도 세션이 유지되며 호스트에 다시 연결하면 이어집니다.
ui-reconnect = 다시 연결
ui-close-pane = 창 닫기
ui-all-sessions = 모든 세션
ui-all-sessions-position =
    { $tab ->
       *[other] 탭 { $tab }, 창 { $pane }
    }
ui-split = 분할
ui-split-new = 창 분할
ui-split-left = 왼쪽으로 분할
ui-split-right = 오른쪽으로 분할
ui-split-up = 위로 분할
ui-split-down = 아래로 분할
ui-expand-pane = 창 최대화
ui-restore-pane = 창 복원
ui-split-move = 창 이동
ui-pane-move-left = 왼쪽으로 이동
ui-pane-move-right = 오른쪽으로 이동
ui-pane-move-up = 위로 이동
ui-pane-move-down = 아래로 이동
ui-pane-move-new-tab = 새 탭으로 이동
ui-duplicate-split = 같은 연결을 새 창에서 열기
ui-keep-session = 세션 유지
ui-keep-on = 켬
ui-keep-off = 끔
ui-keep-off-help = 연결이 끊기거나 탭을 닫으면 실행 중인 명령이 중단됩니다. 호스트 설정에서 세션 유지를 켤 수 있습니다.
ui-pane-bell-minutes =
    { $n ->
       *[other] 벨 · { $n }분 전
    }
ui-pane-bell-hours =
    { $n ->
       *[other] 벨 · { $n }시간 전
    }
ui-pane-bell-days =
    { $n ->
       *[other] 벨 · { $n }일 전
    }
ui-search-placeholder = 찾기(정규식)
ui-search-invalid = 잘못된 패턴
ui-search-no-match = 일치 항목 없음
ui-search-previous = 이전 일치 항목
ui-search-next = 다음 일치 항목
ui-close-search = 찾기 닫기
ui-sidebar-filter = 호스트 필터링
ui-session-switch = 이 세션으로 전환
ui-sidebar-sessions = 현재 세션
ui-sidebar-count =
    { $n ->
       *[other] { $n }
    }
ui-sidebar-disk =
    { $percent ->
       *[other] 디스크 { $percent }
    }
ui-sidebar-cpu =
    { $percent ->
       *[other] CPU { $percent }
    }
ui-scope-all = 모든 호스트
ui-scope-favorites = 즐겨찾기
ui-scope-recent = 최근 연결
ui-sidebar-groups = 그룹
ui-sidebar-tags = 태그
ui-splitter = 크기 조절
ui-panel-left = 사이드바
ui-panel-bottom = 하단 패널
ui-panel-right = 세부 정보
ui-panel-expanded = { $edge }, 펼쳐짐
ui-panel-collapsed = { $edge }, 접힘
ui-panel-unavailable = { $edge }, 이 페이지에서 사용 불가
ui-state-ok = 정상
ui-state-warn = 주의
ui-dock-collapse = 패널 접기
ui-dock-expand = 패널 펼치기
ui-dock-maximize = 패널 최대화
ui-dock-restore = 패널 복원
ui-dock-move-leading = 왼쪽으로 이동
ui-dock-move-bottom = 하단으로 이동
ui-dock-move-trailing = 오른쪽으로 이동
ui-panel-activity = 활동 기록
ui-activity-all = 전체
ui-activity-alerts-only = 경고
ui-activity-empty = 활동 없음
ui-activity-no-alerts = 경고 없음
ui-activity-view-session = 세션 보기
ui-panel-overview-bottom = 활동 및 전송
ui-session-age-minutes =
    { $n ->
       *[other] { $n }분
    }
ui-session-age-hours =
    { $n ->
       *[other] { $n }시간
    }
ui-session-age-days =
    { $n ->
       *[other] { $n }일
    }
ui-transfer-download-from = { $host }에서 다운로드
ui-transfer-upload-to = { $host }에 업로드
ui-transfer-done-at = { $size } · { $time } 완료
ui-panel-hosts = 호스트
ui-panel-filter = 필터
ui-panel-hosts-count =
    { $n ->
       *[other] 호스트 { $n }개
    }
ui-panel-files = 파일
ui-panel-monitor = 모니터
monitor-shared-memory = 공유 메모리 { $size }
ui-monitor-none = 선택한 세션 없음
ui-monitor-local = 로컬 모니터링
ui-monitor-local-hint = 로컬 터미널이 열려 있고 윈도우가 보이면 매초 사용량을 읽습니다. 완전히 가리거나 최소화하면 일시 정지합니다.
ui-monitor-local-off = 로컬 모니터링 꺼짐
ui-monitor-local-off-hint = 켜면 로컬 터미널이 열려 있고 윈도우가 보일 때 매초 측정합니다. 완전히 가리거나 최소화하면 일시 정지합니다.
ui-monitor-collection = 수집
ui-monitor-gpu = GPU
ui-monitor-gpu-max = 최고 { $value }
ui-monitor-gpu-count =
    { $n ->
       *[other] { $n }개
    }
ui-system-config = 구성
ui-system-cores = 코어
monitor-info-arm-cores =
    { $count ->
       *[other] { $count } · 성능 { $performance } + 효율 { $efficiency }
    }
ui-system-physical =
    { $count ->
       *[other] 물리 { $count }개
    }
ui-system-logical =
    { $count ->
       *[other] 논리 { $count }개
    }
ui-system-instructions = 명령어 집합
ui-system-collected = { $time } 수집
ui-system-refresh = 구성 다시 수집
ui-system-local = 이 Mac
    .windows = 이 PC
    .linux = 이 컴퓨터
ui-system-host = 호스트
ui-system-runtime = 실행 상태
ui-system-disk = 드라이브
ui-system-shell = 셸
ui-monitor-off = 리소스 모니터링 꺼짐
ui-monitor-enable = 켜기
ui-monitor-waiting = 연결 후 표시
ui-monitor-range-live = 3분
ui-monitor-range-hour = 1시간
ui-monitor-range-day = 1일
ui-monitor-cpu = CPU
ui-monitor-load = 부하
ui-monitor-core =
    { $n ->
       *[other] 코어 { $n }
    }
ui-monitor-memory = 메모리
ui-monitor-swap = 스왑
ui-monitor-network = 네트워크
ui-monitor-down = 다운로드
ui-monitor-up = 업로드
ui-monitor-io = 디스크 입출력
ui-monitor-read = 읽기
ui-monitor-write = 쓰기
ui-monitor-disks = 디스크
ui-monitor-available = 사용 가능
ui-monitor-high = 높음
ui-monitor-alert = 경고
ui-monitor-enabled = 리소스 모니터링
ui-monitor-enabled-hint = 연결된 호스트의 CPU, 메모리, GPU, 네트워크 및 디스크를 주기적으로 확인합니다
ui-desktop-refresh = 데스크톱 미리보기 새로 고침 간격
ui-monitor-cpu-limit = CPU 경고 기준
ui-monitor-memory-limit = 메모리 경고 기준
ui-monitor-disk-limit = 디스크 경고 기준
ui-monitor-limit-hint = 0으로 설정하면 꺼짐
ui-prompt-sudo-password = sudo 비밀번호
ui-agent-install = 설치
ui-agent-authorize = 권한 부여
ui-agent-uninstall = 에이전트 제거
ui-copy-command = 명령 복사
ui-processes-end = 프로세스 종료
ui-processes-kill = 강제 종료
ui-processes-unknown = 응답이 없습니다. 신호가 전송되었을 수 있습니다
ui-panel-processes = 프로세스
ui-processes-filter = 프로세스 필터링
ui-processes-count =
    { $n ->
       *[other] 프로세스 { $n }개
    }
ui-processes-order-held = 행 선택 중 순서 고정
ui-processes-empty = 일치하는 프로세스 없음
ui-files-up = 상위 폴더
ui-files-path = 경로
ui-files-follow = 터미널 경로 따라가기
ui-files-follow-unreported = 세션에서 디렉터리를 알리지 않았습니다. 경로를 따라가려면 셸 통합이 필요합니다.
ui-files-follow-enable-title = 셸 통합을 켜시겠습니까?
ui-files-follow-enable-note = 세션에서 디렉터리를 알리지 않아 파일 패널이 따라갈 수 없습니다. 켜면 이 호스트에서 새로 여는 터미널이 디렉터리를 알립니다. bash, zsh, fish를 지원합니다.
ui-files-follow-silent = 셸 통합이 켜져 있지만 이 세션에서 디렉터리를 알리지 않았습니다. 새로 여는 터미널부터 적용되며 bash, zsh, fish를 지원합니다.
ui-files-follow-windows = Windows 호스트의 터미널은 디렉터리를 알리지 않아 파일 패널이 따라갈 수 없습니다.
ui-files-filter = 필터
ui-files-refresh = 새로 고침
ui-files-show-hidden = 숨김 파일 표시
ui-files-no-session = 활성 SSH 세션의 파일이 여기에 표시됩니다.
ui-files-offline = 연결 안 됨
ui-files-empty = 빈 폴더
ui-files-no-match = 일치하는 항목 없음
ui-files-kind-folder = 폴더
ui-files-kind-file = 파일
ui-files-kind-link = 링크
ui-files-kind-other = 특수 파일
ui-files-action-open = 열기
ui-files-action-open-external = 외부 편집기로 열기
ui-files-action-open-built-in = 내장 편집기로 열기
ui-files-action-rename = 이름 변경
ui-files-new-folder = 새 폴더
ui-files-upload-files = 파일…
ui-files-upload-folder = 폴더…
ui-files-upload = 업로드…
ui-files-download = 다운로드
ui-files-edit = 편집
ui-files-download-none = 다운로드할 항목 선택
ui-files-name = 이름
ui-files-delete-confirm = 선택한 항목을 삭제하시겠습니까?
ui-files-delete-count =
    { $n ->
       *[other] 항목 { $n }개
    }
ui-files-delete-note = 폴더 안의 모든 항목도 삭제됩니다. 되돌릴 수 없습니다.
ui-files-editor-failed = 편집기를 열 수 없습니다
ui-files-copy-path = 경로 복사
ui-files-move = 다음으로 이동…
ui-files-move-to = 대상 폴더
ui-files-move-action = 이동
ui-files-permissions = 권한…
ui-files-mode-title = 권한
ui-files-mode-octal-invalid = 0~7 사이 숫자 세 자리
ui-files-mode-owner = 소유자
ui-files-mode-group = 그룹
ui-files-mode-others = 기타
ui-files-mode-read = 읽기
ui-files-mode-write = 쓰기
ui-files-mode-execute = 실행
ui-files-mode-octal = 8진수
ui-files-mode-apply = 적용
ui-transfers-download = 다운로드
ui-transfers-upload = 업로드
ui-transfers-action-pause = 일시 정지
ui-transfers-action-resume = 재개
ui-transfers-action-prioritize = 맨 위로 이동
ui-transfers-action-retry = 다시 시도
ui-transfers-action-remove = 제거
ui-transfers-action-reveal = Finder에서 보기
    .windows = 파일 탐색기에서 표시
    .linux = 파일 관리자에서 표시
ui-transfers-action-copy-path = 원격 경로 복사
ui-transfers-running-count =
    { $n ->
       *[other] { $n }개 진행 중
    }
ui-transfers-parallel = 동시 전송
ui-transfers-parallel-n =
    { $n ->
       *[other] 동시 전송 { $n }개
    }
ui-transfers-rate = 속도 제한
ui-transfers-rate-none = 속도 제한 없음
ui-transfers-rate-n =
    { $n ->
       *[other] 제한 { $n } MB/s
    }
ui-transfers-conflict = 같은 이름의 파일
ui-transfers-conflict-ask = 묻기
ui-transfers-conflict-overwrite = 대치
ui-transfers-conflict-skip = 건너뛰기
ui-transfers-pause-all = 모두 일시 정지
ui-transfers-resume-all = 모두 재개
ui-transfers-clear-finished = 완료 기록 지우기
ui-transfers-remaining = 전송 대기
ui-transfers-scope-all = 전체
ui-transfers-scope-running = 진행 중
ui-transfers-scope-queued = 대기 중
ui-transfers-scope-done = 완료
ui-transfers-scope-failed = 실패
ui-transfers-direction = 방향
ui-transfers-hosts = 호스트
ui-transfers-empty = 전송 없음
ui-transfers-no-match = 일치하는 전송 없음
ui-transfers-detail = 세부 정보
ui-transfers-remote-directory = 원격 디렉터리
ui-transfers-local-directory = 로컬 디렉터리
ui-transfers-files = 파일
ui-transfers-started = 시작
ui-transfers-finish = 예상 완료
ui-transfers-speed-history = 속도 · 최근 1분
ui-transfers-speed-current = 현재 { $speed }
ui-transfers-speed-average = 평균 { $speed }
ui-transfers-same-host = 이 호스트의 다른 전송
ui-transfers-protocol = 프로토콜
ui-transfers-protocol-sftp = SFTP
ui-transfers-resume = 이어받기
ui-transfers-resume-supported = 지원됨
ui-transfers-check = 검증
ui-transfers-check-size = 크기 비교
ui-transfers-check-sha256 = 크기 비교 · SHA-256
ui-transfers-after = 완료 시
ui-transfers-notify = 시스템 알림
ui-transfers-skipped = 건너뜀
ui-transfers-failures = 실패한 파일
ui-transfers-conflict-changed = 호스트의 파일이 변경되었을 수 있습니다
ui-transfers-conflict-existing = 기존 파일
ui-transfers-conflict-incoming = 업로드할 파일
ui-transfers-conflict-rest = 이 전송의 나머지 충돌에도 적용
ui-transfers-conflict-more =
    { $n ->
       *[other] 추가로 { $n }개 대기 중
    }
ui-quit-busy-title = Rokan을 종료하시겠습니까?
ui-group-new = 새 그룹
ui-group-rename = 이름 변경
ui-group-delete = 그룹 삭제
ui-group-delete-confirm = 이 그룹을 삭제하시겠습니까?
ui-delete = 삭제
ui-global-search-placeholder = 호스트, 명령 또는 파일 검색
ui-search-empty = 일치 항목 없음
ui-search-hosts = 호스트
ui-search-commands = 명령 기록
ui-search-files = 연결된 호스트의 파일
ui-host-new = 새 호스트
ui-host-import = 가져오기
ui-columns = 열
ui-columns-grouped = 그룹별 표시
ui-columns-reset = 기본 열 복원
ui-more = 더 보기
ui-hosts-filter-alerting = 경고
ui-hosts-refresh = 새로 고침
ui-hosts-list = 목록
ui-hosts-matrix = 매트릭스
ui-hosts-topology = 토폴로지
ui-host-last-connected = 마지막 연결 { $when }
ui-group-collapse = 그룹 접기
ui-group-expand = 그룹 펼치기
ui-hosts-no-match = 일치하는 호스트 없음
ui-hosts-no-match-note = “{ $filter }”에 이름에 “{ $query }”이(가) 포함된 호스트가 없습니다.
ui-host-status-connected = 연결됨
ui-host-status-idle = 연결 안 됨
ui-host-status-sessions =
    { $n ->
       *[other] 연결됨 · 세션 { $n }개
    }
ui-host-sessions-n =
    { $n ->
       *[other] 세션 { $n }
    }
ui-host-delete-confirm = “{ $name }”을(를) 삭제하시겠습니까?
ui-host-action-connect = 연결
ui-host-action-edit = 편집
ui-host-action-duplicate = 호스트 복제
ui-host-action-favorite = 즐겨찾기에 추가
ui-host-action-unfavorite = 즐겨찾기에서 제거
ui-host-action-pin = 메뉴 막대에 고정
    .windows = 시스템 트레이에 고정
    .linux = 시스템 트레이에 고정
ui-host-action-unpin = 메뉴 막대에서 고정 해제
    .windows = 시스템 트레이에서 제거
    .linux = 시스템 트레이에서 제거
ui-host-action-copy-address = 주소 복사
ui-host-action-move = 그룹으로 이동
ui-host-action-delete = 삭제
ui-host-action-disconnect = 연결 해제
ui-host-action-forward = 포워딩
ui-host-action-forward-to = 다른 호스트로 포워딩…
ui-host-detail = 호스트 세부 정보
ui-host-detail-cpu =
    { $n ->
       *[other] 코어 { $n }개
    }
ui-host-detail-kernel = 커널
ui-host-detail-jump = 점프 호스트
ui-host-detail-jump-none = 없음
ui-group-none = 그룹 없음
ui-editor-title-new = 새 호스트
ui-editor-title-edit = 호스트 편집
ui-editor-section-basic = 기본 정보
ui-editor-section-auth = 로그인 방식
ui-editor-section-network = 네트워크
ui-editor-section-session = 세션
ui-editor-section-hostkeys = 호스트 검증
ui-editor-section-deployments = 공개 키 배포
ui-editor-section-forwards = 포트 포워딩
ui-editor-forwards-note = 변경 사항이 즉시 저장됩니다
ui-editor-forwards-none = 포워딩 없음
ui-editor-forwards-after-save = 호스트 저장 후 사용 가능
ui-editor-forwards-add = 포워딩 추가
ui-editor-name = 이름
ui-editor-group = 그룹
ui-editor-group-none = 그룹 없음
ui-editor-host = 호스트 주소
ui-editor-port = 포트
ui-editor-user = 사용자 이름
ui-editor-tags = 태그
ui-editor-notes = 메모
ui-editor-auth-add = 로그인 방식 추가
ui-auth-password = 비밀번호
ui-auth-agent = 로컬 ssh-agent
ui-auth-agent-path = 로컬 ssh-agent 소켓
ui-auth-keyboard = 키보드 대화형
ui-editor-password-saved = 저장됨
ui-editor-password-clear = 저장된 비밀번호 지우기
ui-editor-password-cleared = 저장된 비밀번호가 지워집니다
ui-editor-proxy-password-cleared = 저장된 프록시 비밀번호가 지워집니다
ui-editor-jump = 점프 호스트
ui-editor-jump-add = 점프 호스트 추가
ui-editor-proxy = 프록시
ui-editor-proxy-host = 프록시 호스트
ui-editor-connection = 연결
ui-editor-hostkeys-none = 호스트 키 없음
ui-editor-deployments-none = 배포 기록 없음
ui-editor-keepalive = 연결 유지 간격
ui-editor-encoding = 문자 인코딩
ui-editor-startup = 시작 명령
ui-editor-forward-agent = 로컬 ssh-agent 포워딩
ui-editor-forward-agent-note = 연결 중 호스트가 로컬 ssh-agent의 키를 사용할 수 있습니다
ui-editor-shell-integration = 셸 통합
ui-editor-shell-integration-note = Rokan 통합 스크립트로 호스트 셸을 시작해 터미널이 현재 디렉터리와 각 명령의 시작 및 끝을 인식합니다. bash, zsh, fish를 지원합니다. 세션이 시작하자마자 종료되면 끄세요.
ui-editor-keep = 세션 유지
ui-editor-keep-help = 호스트의 Rokan 에이전트가 터미널 세션을 유지합니다. 탭을 닫거나 앱을 종료하거나 연결이 끊겨도 다음 연결 시 세션이 이어집니다.
ui-editor-test = 연결 테스트
ui-close = 닫기
ui-editor-mode = 편집 모드
ui-editor-mode-simple = 기본
ui-editor-mode-advanced = 고급
ui-editor-host-note = user@host:port 붙여넣기
ui-editor-address-password = 비밀번호는 주소 대신 인증 항목에 입력하세요
ui-editor-address-user = @ 앞에 사용자 이름이 없습니다
ui-editor-address-port = 포트는 숫자여야 합니다
ui-editor-address-host = 대괄호와 추가 콜론은 IPv6 주소에만 사용할 수 있습니다
ui-editor-name-note = 비워 두면 호스트 주소 사용
ui-editor-password-note = 자격 증명 보관함에 저장
ui-editor-auth-key = SSH 키
ui-editor-keys-none = 키 없음
ui-editor-auth-advanced = 고급 모드에서 열기
ui-editor-clear-confirm = 저장된 비밀번호를 지우고 저장하시겠습니까?
ui-editor-test-ok = 테스트 성공
ui-proxy-none = 사용 안 함
ui-move-up = 위로 이동
ui-move-down = 아래로 이동
ui-move-left = 왼쪽으로 이동
ui-move-right = 오른쪽으로 이동
ui-remove = 제거
ui-move-up-named = { $name } 위로 이동
ui-move-down-named = { $name } 아래로 이동
ui-remove-named = { $name } 제거
ui-list-position =
    { $index ->
       *[other] { $count }개 중 { $index }번째
    }
ui-save = 저장
ui-save-connect = 저장 후 연결
ui-discard-confirm = 변경 사항을 버리시겠습니까?
ui-discard = 버리기
ui-keep-editing = 계속 편집
ui-hostkey-remove-confirm = 이 호스트 키를 제거하시겠습니까?
ui-deploy-resume = 재확인 후 재개
ui-deploy-verify = 검증
ui-deploy-redeploy = 다시 배포
ui-deploy-revoke = 철회
ui-deploy-revoke-resume = 철회 재개
ui-deploy-revoke-confirm = 이 배포를 철회하시겠습니까?
ui-deploy-revoke-manual = 수동 확인 후 철회하시겠습니까?
ui-delete-revoke-title = 삭제하기 전에 철회하시겠습니까?
ui-delete-revoke-then-delete = 철회 후 삭제
ui-delete-revoke-local-only = 로컬 기록만 삭제
ui-delete-revoke-keeps = 로컬 기록만 삭제하면 호스트의 공개 키는 유지됩니다
ui-delete-revoke-unavailable = 자동 철회를 사용할 수 없습니다. 호스트의 공개 키를 직접 확인하세요.
ui-delete-revoke-cancelled = 철회를 취소했습니다. 로컬 기록과 키는 유지됩니다.
ui-delete-revoke-done = 철회됨
ui-delete-revoke-remaining = 철회 안 됨
ui-import-title = 호스트 가져오기
ui-import-read-only = 가져와도 원본 파일은 변경되지 않습니다
ui-import-source = 원본
ui-import-source-ssh = SSH 구성 파일
ui-import-source-csv = CSV 표
ui-import-choose = 경로 선택…
ui-import-overwrite = 덮어쓰기
ui-import-create-n =
    { $n ->
       *[other] 신규 { $n }개
    }
ui-import-overwrite-n =
    { $n ->
       *[other] 덮어쓰기 { $n }개
    }
ui-import-ready-n =
    { $n ->
       *[other] 가져올 수 있음 { $n }개
    }
ui-import-existing-n =
    { $n ->
       *[other] 기존 { $n }개
    }
ui-import-total-n =
    { $n ->
       *[other] 구성 { $n }개
    }
ui-import-unsupported-n =
    { $n ->
       *[other] 가져올 수 없음 { $n }개
    }
ui-import-selected =
    { $n ->
       *[other] 선택 { $n }개 · 가져오기 가능 { $total }개
    }
ui-import-encrypted = 가져온 로그인 정보는 암호화하여 저장합니다
ui-import-section =
    { $n ->
       *[other] { $group } { $n }
    }
ui-import-address = 주소
ui-import-duplicates = 기존 호스트
ui-import-duplicates-skip = 건너뛰기
ui-import-duplicates-mixed = 일부 덮어쓰기
ui-import-target = 가져올 위치
ui-import-target-keep = 기존 그룹 유지
ui-import-target-new = 새 그룹…
ui-import-target-name = 그룹 이름
ui-import-ignored = 무시한 항목
ui-import-show-details = 세부 정보 보기
ui-import-hide-details = 세부 정보 가리기
ui-select-all = 모두 선택
ui-import-has-password = 비밀번호 읽음
ui-import-keys = 개인 키
ui-import-keys-n =
    { $n ->
       *[other] 개인 키 { $n }개
    }
ui-import-passphrase = 암호 문구
ui-import-unsupported = 지원 안 함
ui-import-report = 가져오기 완료
ui-import-password-failed = 다시 입력할 비밀번호
ui-done = 완료
ui-settings-keys = 호스트 및 SSH 키
ui-key-generate = 키 생성
ui-key-import = 개인 키 가져오기
ui-key-name = 이름
ui-key-file = 파일 선택…
ui-key-file-too-large = 파일이 1 MiB를 초과합니다
ui-key-passphrase = 암호 문구
ui-key-algorithm = 유형
ui-key-fingerprint = 지문
ui-key-used-by = 사용 호스트
ui-key-unused = 사용 안 함
ui-keys-title = 호스트 및 SSH 키
ui-known-hosts = 신뢰하는 호스트
ui-keys-root = 마스터 키
ui-keys-root-stored = 시스템 키체인에 저장됨
    .windows = Windows 자격 증명 관리자에 저장됨
    .linux = 시스템 키링에 저장됨
ui-keys-root-protected = 잠금 비밀번호로 보호됨
ui-keys-root-unprotected = 잠금 비밀번호 없음
ui-keys-records = 기록
ui-key-state = 상태
ui-key-created = 생성일
ui-key-state-weak = 키 정책에 맞지 않음
ui-key-state-pending = 배포 안 됨
ui-key-no-export = 내보내기 불가
ui-known-host = 호스트
ui-known-host-used-by = 관련 호스트
ui-known-host-added = 최초 신뢰일
ui-known-host-remove = 신뢰 취소
ui-known-host-remove-confirm = “{ $host }” 신뢰를 취소하시겠습니까?
ui-known-host-remove-note = 다음 연결 시 호스트 지문을 다시 확인합니다. 저장된 호스트는 영향을 받지 않습니다. OpenSSH 신뢰 기록은 계속 적용될 수 있습니다.
ui-known-hosts-empty = 신뢰하는 호스트 없음
ui-key-public = 공개 키
ui-key-copy = 공개 키 복사
ui-key-deploy-target = 배포 대상
ui-key-deploy = 배포
ui-key-deployments = 배포 기록
ui-key-rename = 이름 변경
ui-key-delete = 키 삭제
ui-key-delete-confirm = 이 키를 삭제하시겠습니까?
ui-create = 생성
ui-prompt-hostkey-title = 호스트 지문 확인
ui-prompt-password-title = 비밀번호
ui-prompt-auth-title = 인증
ui-prompt-trust = 신뢰하고 연결
ui-prompt-submit = 계속
ui-prompt-more-n =
    { $n ->
       *[other] 추가 대기 { $n }개
    }
ui-hostkey-details = 세부 정보 보기
ui-hostkey-known = 이전 지문
ui-hostkey-presented = 새 지문
ui-hostkey-replace = 교체하고 신뢰
ui-hostkey-trust = 이 호스트 키 신뢰
ui-hostkey-fingerprint = 지문
ui-banner-dismiss = 닫기
ui-forwards-scope-all = 전체
ui-forwards-scope-running = 실행 중
ui-forwards-scope-stopped = 중지됨
ui-forwards-scope-failed = 시작 실패
ui-forwards-running-count =
    { $n ->
       *[other] 실행 중 { $n }개
    }
ui-forward-new = 새 포트 포워딩
ui-forwards-stop-all = 모두 중지
ui-forwards-stop-all-confirm = 모든 포트 포워딩을 중지하시겠습니까?
ui-forwards-stop-all-note = { $names } 중지 시 해당 포트를 통한 연결이 끊깁니다.
ui-forwards-empty = 포워딩 없음
ui-forwards-no-match = 일치하는 포워딩 없음
ui-clear-filter = 필터 지우기
ui-forward-kind-local = 로컬 포워딩
ui-forward-kind-remote = 원격 포워딩
ui-forward-kind-dynamic = 동적 프록시
ui-forward-about-local = 원격 네트워크 서비스를 로컬 포트에 연결합니다. 이 Mac에서 호스트 데이터베이스를 사용할 때 유용합니다.
    .windows = 원격 네트워크 서비스를 로컬 포트에 연결합니다. 이 PC에서 호스트 데이터베이스를 사용할 때 유용합니다.
    .linux = 원격 네트워크 서비스를 로컬 포트에 연결합니다. 이 컴퓨터에서 호스트 데이터베이스를 사용할 때 유용합니다.
ui-forward-about-remote = 원격 호스트에 로컬 포트를 공개합니다. 호스트에서 이 Mac의 개발 서비스에 접근할 수 있습니다.
    .windows = 원격 호스트에 로컬 포트를 공개합니다. 호스트에서 이 PC의 개발 서비스에 접근할 수 있습니다.
    .linux = 원격 호스트에 로컬 포트를 공개합니다. 호스트에서 이 컴퓨터의 개발 서비스에 접근할 수 있습니다.
ui-forward-about-dynamic = 로컬 SOCKS5 프록시를 엽니다. 프록시를 지나는 모든 트래픽은 이 호스트가 전달합니다.
ui-forward-title-edit = 포트 포워딩 편집
ui-forward-kind = 유형
ui-forward-host = 호스트
ui-forward-host-placeholder = 선택한 호스트 없음
ui-forward-bind = 수신 주소
ui-forward-bind-remote-note = 포트 접근 범위는 서버에서 결정합니다. 비워 두면 모든 주소를 요청합니다.
ui-forward-port = 수신 포트
ui-forward-target-host = 대상 호스트
ui-forward-target-port = 대상 포트
ui-forward-auto-start = SSH 연결 시 자동 시작
ui-forward-node-local = 로컬
ui-forward-node-exit = 출구
ui-forward-node-remote = 원격 호스트
ui-forward-action-start = 시작
ui-forward-action-stop = 중지
ui-forward-action-open = 브라우저에서 열기
ui-forward-open-failed = 주소를 열 수 없습니다
ui-forward-delete-confirm = 이 포워딩을 삭제하시겠습니까?
ui-forwards-detail = 세부 정보
ui-forwards-sidebar-kinds = 유형
ui-forwards-sidebar-hosts = 호스트
ui-forward-detail-listen-local = 로컬 수신 주소
ui-forward-detail-listen-remote = 요청한 원격 수신 주소
ui-forward-detail-target = 대상 주소
ui-forward-detail-since = 가동 시간
ui-forward-detail-traffic = 누적 트래픽
ui-forward-traffic-history = 트래픽 · 5분
ui-forward-detail-open =
    { $n ->
       *[other] 현재 연결 { $n }개
    }
ui-forward-detail-events = 활동 기록
ui-forward-detail-access = 접근 가능한 기기
ui-forward-access-local = 이 Mac만
    .windows = 이 PC만
    .linux = 이 컴퓨터만
ui-forward-access-server = 서버에서 결정
ui-forward-reconnect-note = 포워딩 일시 정지 후 재연결 시 재개
ui-yes = 예
ui-no = 아니요

ui-root-change-title = 마스터 키 변경
ui-root-change-note = 확인하기 전에 24단어를 저장하세요. 확인 전에는 윈도우를 닫아 취소할 수 있습니다. 확인 후에는 변경이 끝날 때까지 기다리세요. 이전 백업을 열려면 기존 단어도 보관하세요.
ui-root-change-progress = 마스터 키 변경 중…
ui-root-change-mark-failed = 새 마스터 키가 적용되었지만 Rokan이 복구 키의 백업 완료 상태를 기록하지 못했습니다. 다시 시도하면 백업 상태만 저장합니다.
ui-root-change-retry = 백업 상태 저장 재시도
ui-root-change-confirm = 저장 완료, 마스터 키 변경
ui-root-change-complete = 마스터 키가 변경되었습니다. 새 복구 키로 사용할 백업을 새로 내보내세요.
ui-root-change-export = 새 백업 내보내기…
ui-root-change-restart-title = Rokan 다시 열기

activity-connected = { $name } 연결됨
activity-disconnected = { $name } 연결 끊김
activity-failed = { $name } 연결 실패
activity-bell = { $name } · 터미널 벨
activity-cpu-raised = { $name } CPU 사용률 한도 초과
activity-cpu-cleared = { $name } CPU 사용률 정상 복귀
activity-memory-raised = { $name } 메모리 사용률 한도 초과
activity-memory-cleared = { $name } 메모리 사용률 정상 복귀
activity-disk-raised = { $name } 디스크 사용률 한도 초과
activity-disk-cleared = { $name } 디스크 사용률 정상 복귀
activity-upload-done = { $file } 파일을 { $name }에 업로드함
activity-upload-failed = { $name } 업로드 실패
activity-download-done = { $name } 다운로드 완료
activity-download-failed = { $name } 다운로드 실패
activity-detail-exit =
    { $code ->
       *[other] 종료 코드 { $code }
    }
activity-detail-usage =
    { $percent ->
       *[other] 사용률 { $percent }
    }
activity-detail-done = { $size }

tray-ssh-count =
    { $n ->
       *[other] 연결 { $n }개
    }
tray-local-count =
    { $n ->
       *[other] 로컬 터미널 { $n }개
    }
tray-forwards-count =
    { $n ->
       *[other] 포트 포워딩 { $n }개
    }
tray-transfers-count =
    { $n ->
       *[other] 전송 { $n }개
    }
tray-pinned-count =
    { $n ->
       *[other] 고정 호스트 { $n }개
    }
tray-counts-list = { $left }, { $right }
tray-quit-message = 현재 실행 중인 작업은 { $summary }입니다. Rokan을 종료하면 해당 작업도 종료됩니다.
tray-quit-message-transfers = { tray-quit-message } 완료되지 않은 전송은 취소됩니다.
tray-quit-unsaved = 저장하지 않은 파일: { $names }. 종료하면 변경 사항이 사라집니다.

ui-tray-label = Rokan
ui-tray-label-attention = Rokan 확인 필요
ui-tray-label-locked = Rokan 잠김
ui-tray-sessions =
    { $n ->
       *[other] 연결됨 { $n }개
    }
ui-tray-notification = 새 알림
ui-tray-reconnecting = 다시 연결 중
ui-tray-disconnected = 연결 끊김
ui-tray-more =
    { $n ->
       *[other] 외 { $n }개…
    }
ui-tray-idle = 활동 없음
ui-tray-open = 기본 윈도우 보기

pin-limit = 호스트는 최대 4개까지 고정할 수 있습니다.
pin-metrics = 서로 다른 지표를 1~3개 선택하세요.
pin-key-unknown = 터미널을 열어 알 수 없는 호스트 키를 확인하세요.
pin-key-changed = 호스트 키가 변경되었거나 철회되었습니다. 다시 연결하기 전에 확인하세요.
pin-key-undecidable = 호스트 키를 검증하지 못했습니다.
pin-interaction = 이 호스트에 연결하려면 대화형 로그인이 필요합니다.
pin-failed = 호스트에 연결하지 못했습니다.
background-retrying = 연결할 수 없어 백그라운드에서 다시 시도하는 중입니다.

ui-pin-ordinal =
    { $n ->
       *[other] 고정 호스트 { $n }
    }
ui-pin-connecting = 연결 중
ui-pin-needs-trust = 신뢰 확인 필요
ui-pin-disk = 디스크
ui-pin-cpu-trend = CPU · 3분
ui-pin-unpin = 고정 해제
ui-settings-menubar = 메뉴 막대
ui-settings-tray = 시스템 트레이
ui-pin-servers = 고정 호스트
ui-pin-add = 호스트 추가
ui-pin-add-placeholder = 호스트 선택…
ui-pin-limit-hint = 호스트는 최대 4개까지 고정할 수 있습니다.
ui-pin-style = 아이콘 스타일
ui-pin-bars = 막대
ui-pin-rings = 고리
ui-pin-number = 숫자
ui-pin-show-names = 짧은 이름 표시
ui-pin-hide-when-locked = 잠금 시 가리기
ui-pin-hide-default = 호스트 고정 시 Rokan 아이콘 가리기
ui-shot-buttons = 버튼
ui-shot-primary = 기본
ui-shot-secondary = 보조
ui-shot-text = 텍스트
ui-shot-danger = 위험
ui-shot-delete = 호스트 삭제
ui-shot-default = 기본값
ui-shot-hover = 마우스 오버
ui-shot-pressed = 눌림
ui-shot-focus = 키보드 초점
ui-shot-disabled = 비활성화됨
ui-shot-controls = 아이콘 버튼, 스위치 및 체크상자
ui-shot-badge = 알림 있음
ui-shot-open = 펼쳐짐
ui-shot-closed = 접힘
ui-shot-absent = 이 페이지에서 사용 불가
ui-shot-unchecked = 선택 안 됨
ui-shot-checked = 선택됨
ui-shot-mixed = 일부 선택됨
ui-shot-tabs = 탭 및 세그먼트
ui-shot-disk-usage = 디스크 사용량
ui-shot-container-list = 컨테이너 목록
ui-shot-nginx-status = nginx 상태
ui-shot-nginx-log = nginx 오류 로그
ui-shot-update-packages = 패키지 목록 업데이트
ui-shot-panels = 패널
ui-shot-bell = prod-web-01 · claude · 터미널 벨
ui-shot-usage = prod-db-01 · /var 91% 사용
ui-shot-connected = prod-web-01 연결됨
ui-shot-key = SSH 키 id_ed25519
ui-shot-forward = 포워딩 시작 8080 → prod-web-01:8080
ui-shot-disconnected = test-worker-01 연결 끊김
ui-shot-server-closed = 서버에서 연결 종료
ui-shot-table = 표
ui-shot-production = 운영 환경
ui-shot-system = 시스템
ui-shot-latency = 지연 시간
ui-shot-recent = 마지막 연결 4시간 전
ui-host-never = 연결한 적 없음
ui-shot-inputs = 입력 및 표시
ui-shot-error = 잘못된 입력
ui-shot-invalid = 올바른 호스트 이름 또는 IP 주소를 입력하세요
ui-shot-near = 임계값 근접
ui-shot-denied = 거부됨
ui-shot-claude-ask = 상태 확인 제한 시간을 3초에서 5초로 늘리고 테스트 추가
ui-shot-claude-edited = 편집함
ui-shot-claude-run = 실행함
ui-shot-claude-commit = 변경 사항을 커밋하시겠습니까?
ui-shot-claude-choices = 1. 예   2. 예, 다시 묻지 않기   3. 아니요
ui-menu-check-updates = 업데이트 확인…
ui-menu-install-update = { $version } 설치 후 재시작…
ui-settings-about = 정보
ui-about-version = 버전 { $version }
ui-settings-updates = 업데이트
ui-update-check = 업데이트 확인
ui-update-to = { $version } 버전으로 업데이트
ui-update-install = 설치 후 재시작
ui-update-checking = 확인 중…
ui-update-up-to-date = 최신 버전입니다
ui-update-downloading = { $version } 다운로드 중…
ui-update-ready = { $version } 다운로드 완료
ui-update-button = 업데이트
ui-update-failed = { $version } 업데이트 실패. 클릭하여 다시 시도
ui-update-hide = 3일 동안 숨기기
ui-update-hidden = 업데이트 알림을 3일 동안 숨겼습니다. 설정의 ‘정보’에서 계속 업데이트할 수 있습니다
ui-update-move = 자동 업데이트를 사용하려면 Rokan을 응용 프로그램 폴더로 이동하세요
ui-update-install-required = 자동 업데이트를 사용하려면 설치 프로그램으로 Rokan을 설치하세요
ui-update-off = 이 빌드에서는 업데이트 불가
ui-update-system = { $version } 버전을 사용할 수 있습니다. 시스템의 소프트웨어 업데이트로 설치하세요
ui-update-auto-download = 업데이트 자동 다운로드
ui-update-auto-download-hint = 백그라운드에서 다운로드한 후 여기와 앱 메뉴에 알립니다. Rokan을 종료하거나 ‘설치 후 재시작’을 클릭하면 설치합니다.
    .windows = 백그라운드에서 업데이트를 다운로드하고 Rokan 종료 시 설치합니다. 여기에서 업데이트를 설치하고 Rokan을 다시 시작할 수도 있습니다.
    .linux = 백그라운드에서 업데이트를 다운로드하고 Rokan 종료 시 설치합니다. 여기에서 업데이트를 설치하고 Rokan을 다시 시작할 수도 있습니다.
ui-release-notes = 릴리스 노트
ui-release-notes-current = 이 버전의 변경 사항
ui-release-notes-new = { $version } 변경 사항
ui-release-notes-missing = 이 빌드에 포함되지 않음
ui-update-relaunch-title = 업데이트를 설치하고 재시작하시겠습니까?
ui-update-relaunch-busy =
    { $transfers ->
       *[other] 진행 중인 전송 { $transfers }개, 로컬 터미널 { $local }개. 재시작하면 전송이 중단되고 로컬 터미널이 닫힙니다.
    }
ui-update-relaunch = 재시작
ui-chart-seconds-ago =
    { $n ->
       *[other] { $n }초 전
    }
ui-command-history-button = 명령 기록
ui-monitor-other-interfaces = 기타 네트워크 인터페이스
ui-monitor-processes-by = { $column } 기준 정렬
ui-activity-alerts-count =
    { $n ->
       *[other] 경고 { $n }개
    }
ui-monitor-range = 시간 범위
ui-host-delete-note = 저장된 호스트 설정이 삭제됩니다. 되돌릴 수 없습니다.
ui-host-resources = 리소스
ui-host-by-cpu = CPU 사용률순
ui-host-disk-help = 마운트 지점 중 최고 사용률
ui-host-transfer-count =
    { $n ->
       *[other] { $n }개 진행 중
    }
ui-columns-visible = 표시할 열
ui-columns-fixed = 항상 표시
ui-import-warnings = 가져오기 경고
ui-host-connecting = 연결 설정 중
ui-host-reconnecting =
    { $attempt ->
       *[other] 재연결 중 · { $attempt }번째 시도 · { $secs }초 후 재시도
    }
ui-host-stop = 재시도 중지
ui-host-login-failed = 로그인 실패
ui-host-login-edit = 호스트 편집…
ui-host-failed = 연결 실패
ui-host-key-changed = 호스트 키 변경됨
ui-host-key-review = 키 확인
ui-host-columns = 표시할 열 · 드래그하여 순서 변경
ui-host-size-columns = 열 너비 자동 맞춤
ui-monitor-cores = 코어별
monitor-read-timeout = 측정 시간이 초과되었습니다.
monitor-no-reading = 호스트가 유효한 측정값을 반환하지 않았습니다.
ui-monitor-updating = 업데이트 중
ui-monitor-stale = 오래된 데이터
ui-monitor-unavailable = 데이터를 가져올 수 없습니다
ui-monitor-error = 원래 오류
ui-monitor-source = 데이터 출처
ui-monitor-load-minute = 1분 부하
ui-login-address = 주소
ui-login-attempted = 시도한 로그인 방식
ui-login-available = 사용 가능한 로그인 방식
ui-login-server = 서버 응답
ui-login-raw = 원래 오류
ui-login-copy = 세부 정보 복사
ui-empty-hosts-note = 호스트를 만들거나 SSH 구성 파일에서 가져오세요. 새 Mac에서는 백업 파일이나 클라우드에서 복원할 수 있습니다.
    .windows = SSH 구성 파일에서 호스트를 가져올 수 있습니다.
    .linux = 호스트를 만들거나 SSH 구성 파일에서 가져오세요. 새 컴퓨터에서는 백업 파일이나 클라우드에서 복원할 수 있습니다.
ui-empty-hosts-import = SSH 구성에서 가져오기…
ui-search-select = 선택
ui-search-open = 열기
ui-replace-title = “{ $name }”을(를) 교체하시겠습니까?
ui-monitor-limits = 경고 임계값
ui-search-current = 현재 호스트
ui-search-ranked = 호스트 · 지연 시간 오름차순
ui-search-actions = 작업
ui-search-terminal = 터미널 열기
ui-search-address = 주소 { $address } 사용
ui-search-create = { $address } 호스트 만들기
ui-search-connect = { $name }에 연결
ui-search-host-terminal = { $name }에서 터미널 열기
ui-search-fill = 명령 모음에 삽입
ui-search-nothing = “{ $query }” 검색 결과 없음
ui-filter-note = 다른 검색어를 입력하거나 필터를 지우세요.
batch-invalid = 호스트 설정이 변경되었을 수 있습니다. 명령과 선택한 호스트를 확인하고 다시 승인하세요.
batch-busy = 20개 모두 실행 중입니다. 명령을 중지하거나 하나가 끝날 때까지 기다리세요.
batch-no-code = 서버가 종료 상태 없이 채널을 닫았습니다.
ui-batch = 일괄 실행
ui-batch-exit = 일괄 실행 종료
ui-batch-selected =
    { $count ->
       *[other] 선택한 호스트 { $count }개
    }
ui-batch-targets =
    { $count ->
       *[other] 대상 호스트 · { $count }개
    }
ui-batch-first = 먼저 연결
ui-batch-hint = 오프라인 호스트는 실행 전에 연결합니다.
ui-batch-limit = 각 호스트의 로그인 사용자로 실행합니다. 제한 시간은 60초입니다.
ui-batch-clear = 선택 해제
ui-batch-command = 명령 입력
ui-batch-run =
    { $count ->
       *[other] 선택한 호스트에서 실행({ $count }개)
    }
ui-batch-confirm =
    { $count ->
       *[other] 선택한 호스트에서 실행하시겠습니까?({ $count }개)
    }
ui-batch-note = 각 호스트의 로그인 사용자로 실행하며 되돌릴 수 없습니다. 아래 실행 결과를 확인하세요.
ui-batch-execute = 실행
ui-batch-results = 실행 결과
ui-batch-summary =
    { $count ->
       *[other] 호스트 { $count }개 · 성공 { $ok } · 실패 { $failed } · 실행 중 { $active }
    }
ui-batch-retry = 실패 항목 재시도
ui-batch-copy = 모두 복사
ui-batch-running = 실행 중
ui-batch-timeout = 시간 초과(원격에서 계속 실행 중일 수 있음)
ui-batch-stopped = 중지됨(원격에서 계속 실행 중일 수 있음)
ui-batch-code =
    { $code ->
       *[other] 종료 코드 { $code }
    }
ui-batch-time =
    { $seconds ->
       *[other] { $seconds }초
    }
ui-batch-truncated = 출력을 1 MB에서 잘랐습니다
ui-batch-show =
    { $count ->
       *[other] 모두 보기({ $count }줄)
    }
ui-batch-collapse = 처음 5줄 보기
ui-batch-history = 최근 실행
ui-batch-select = { $name } 선택
quick-invalid = 올바른 이름과 명령을 입력하세요.
quick-group-mismatch = 명령은 같은 그룹 안에서만 순서를 바꿀 수 있습니다.
quick-missing = 이 명령은 더 이상 존재하지 않습니다.
ui-quick = 빠른 명령
ui-quick-manage = 빠른 명령 관리…
ui-quick-add = 새 빠른 명령
ui-quick-command = 명령
ui-quick-order = 명령 패널에서 드래그해 순서를 바꾸세요.
ui-quick-edit = “{ $name }” 편집
ui-quick-help = 삽입은 현재 창에 명령을 넣고 즉시 실행은 Return까지 입력합니다. 입력 동기화 중에는 모든 수신 창으로 전송합니다.
    .windows = 삽입은 현재 창에 명령을 넣고 즉시 실행은 Enter까지 입력합니다. 입력 동기화 중에는 모든 수신 창으로 전송합니다.
    .linux = 삽입은 현재 창에 명령을 넣고 즉시 실행은 Enter까지 입력합니다. 입력 동기화 중에는 모든 수신 창으로 전송합니다.
ui-quick-modified = 수정일 { $date }
ui-quick-delete = “{ $name }”을(를) 삭제하시겠습니까?
ui-quick-delete-note = 저장된 명령을 삭제합니다. 되돌릴 수 없습니다.
ui-quick-name-required = 이름을 입력하세요.
ui-quick-command-required = 명령을 입력하세요.
widgets-invalid = 모니터 배치에 알 수 없거나 중복된 항목이 있습니다.
ui-widgets-edit = 모니터 배치 편집
ui-widgets-add = 지표 추가
ui-widgets-reset = 기본 배치 복원
ui-widgets-bar = 막대
ui-widgets-ring = 고리
ui-widgets-line = 꺾은선
ui-widgets-value = 값
ui-widgets-remove = { $name } 제거
ui-widgets-latency = 지연 시간
ui-widgets-rate = 최근 3분 최고값 기준
tray-batches-count =
    { $n ->
       *[other] 일괄 작업 { $n }개 실행 중
    }
ui-update-batches =
    { $n ->
       *[other] 일괄 작업 { $n }개 실행 중. 원격 명령은 계속 실행될 수 있습니다.
    }
quick-read-error = 일부 빠른 명령을 불러오지 못했습니다. 원본 데이터를 보존하고 편집을 비활성화했습니다.
ui-login-no-banner = 없음
ui-files-root = 루트 디렉터리
ui-files-ancestors = 숨김 상위 디렉터리 표시
ui-settings-interface = 인터페이스
ui-security-credentials = 비밀번호 및 복구 키
ui-batch-output-note = 표준 출력과 오류를 도착 순서대로 호스트당 최대 1 MB까지 표시합니다
ui-keys-tab = 키

containers-connecting = 연결 중…
containers-loading = 컨테이너 읽는 중…
containers-unavailable = 호스트를 사용할 수 없습니다. 다시 연결하세요.
containers-not-installed = docker 명령을 찾을 수 없습니다. Docker를 설치하면 여기에 컨테이너, 이미지, 볼륨 및 네트워크가 표시됩니다.
containers-denied = Docker 접근이 거부되었고 비밀번호 없는 sudo를 사용할 수 없습니다. docker 그룹에 가입한 뒤 다시 연결하세요. 그룹 구성원은 root 권한을 가집니다.
containers-daemon-down = docker.service가 비활성 상태입니다.
containers-no-compose = 프로젝트를 관리하려면 Docker Compose를 설치하세요.
containers-changed = 컨테이너가 변경되었습니다. 새로 고친 목록을 확인하세요.
containers-invalid-env = 변수는 NAME=value 형식으로 입력하세요. 이름에는 공백을 넣거나 맨 앞에 #을 쓸 수 없습니다.
containers-invalid-image = 올바른 이미지 이름을 입력하세요.
containers-invalid-output = Docker 응답이 올바르지 않습니다.
containers-newline = 줄 바꿈은 사용할 수 없습니다. 매핑과 변수를 각각 입력하세요.
containers-nul = 필드에 널 문자를 사용할 수 없습니다.
containers-file-error = Compose 파일을 읽을 수 없습니다. 권한, UTF-8 인코딩 및 1 MiB 크기 제한을 확인하세요.
containers-in-use = { $names }에서 이 볼륨을 사용 중입니다. 볼륨을 삭제하기 전에 { $names }을(를) 중지하고 삭제하세요.
containers-builtin = 기본 제공 네트워크는 삭제할 수 없습니다.
containers-no-dangling = 사용하지 않는 태그 없는 이미지가 없습니다.
containers-cancelled = 가져오기를 취소했습니다.
containers-ended = 완료되었습니다.
containers-exit =
    { $code ->
       *[other] Docker가 코드 { $code }로 종료되었습니다.
    }
containers-closed = 원격 채널이 종료 코드 없이 닫혔습니다.
containers-route-changed = 연결이 변경되었거나 끊겼습니다.
containers-too-slow = 출력이 너무 빨라 스트림을 닫았습니다.
containers-disconnected = SSH 연결이 끊겼습니다.
containers-start = 시작
containers-stop = 중지
containers-restart = 다시 시작
containers-remove = 컨테이너 삭제
containers-start-all = 모두 시작
containers-stop-all = 모두 중지
containers-restart-all = 모두 다시 시작
containers-rebuild = 다시 빌드 후 시작
containers-down = 중지 후 삭제(down)
containers-remove-image = 이미지 삭제
containers-prune = 정리
containers-remove-volume = 볼륨 삭제
containers-remove-network = 네트워크 삭제
containers-run = 컨테이너 생성
containers-pull = 이미지 가져오기
containers-stop-title = “{ $name }”을(를) 중지하시겠습니까?
containers-stop-body = 컨테이너의 서비스가 중지됩니다.
containers-remove-title = 컨테이너 “{ $name }”을(를) 삭제하시겠습니까?
containers-remove-body = 컨테이너와 파일 시스템 변경 사항 및 로그가 삭제됩니다. 이미지 { $extra }은(는) 유지됩니다.
containers-image-title = 이미지 “{ $name }”을(를) 삭제하시겠습니까?
containers-image-body = 이 이미지를 쓰는 컨테이너가 없습니다. 삭제 시 최대 { $size } 확보됩니다. 다시 사용하려면 다시 가져와야 합니다.
containers-prune-title = 태그 없는 이미지를 정리하시겠습니까?
containers-prune-body = 다음 태그 없는 이미지는 사용 중이 아닙니다. 삭제하면 최대 { $size } 확보됩니다.
containers-stop-all-title = “{ $name }”의 모든 컨테이너를 중지하시겠습니까?
containers-stop-all-body = 다음 컨테이너가 중지되고 서비스가 중단됩니다. { $extra }
containers-down-title = Compose 프로젝트 “{ $name }”을(를) 중지하고 삭제하시겠습니까?
containers-mounts-unknown = 마운트를 읽을 수 없습니다. 익명 볼륨은 유지됩니다.
containers-tag-body = 선택한 태그만 삭제하고 다른 태그는 유지합니다. 마지막 태그를 삭제하면 이미지도 삭제될 수 있습니다.
containers-down-body = docker compose down으로 { $extra } 및 프로젝트 네트워크를 중지하고 삭제합니다. 컨테이너의 쓰기 가능 레이어와 로그는 삭제되며 명명된 볼륨은 유지됩니다.
containers-volume-title = 볼륨 “{ $name }”을(를) 삭제하시겠습니까?
containers-volume-body = 이 볼륨의 모든 데이터가 영구 삭제됩니다.
containers-network-title = 네트워크 “{ $name }”을(를) 삭제하시겠습니까?
containers-network-body = 다시 사용하려면 네트워크를 다시 만들어야 합니다.

ui-container-add-env = 환경 변수 추가
ui-container-add-mount = 마운트 추가
ui-container-add-port = 포트 매핑 추가
ui-container-anonymous = 익명 볼륨도 삭제
ui-container-attached = 연결된 컨테이너
ui-container-background = 백그라운드에서 계속
ui-container-anonymous-mark = 익명
ui-container-builtin = 기본 제공
ui-container-check = 다시 확인
ui-container-choose = 호스트 선택
ui-container-compose = Compose 파일
ui-container-create = 생성 후 시작
ui-container-created = 생성 시각
ui-container-dangling = 태그 없음
ui-container-unless = 직접 중지하지 않으면 자동 재시작
ui-container-unless-short = 중지 전까지 재시작(unless-stopped)
ui-container-always = 항상 재시작
ui-container-never = 자동 재시작 안 함
ui-container-failure = 실패 시 재시작
ui-container-passed = 통과
ui-container-starting = 확인 중
ui-container-unhealthy = 비정상
ui-container-interval =
    { $n ->
       *[other] { $n }초마다 확인
    }
ui-container-ip = IP 주소
ui-container-limit = 메모리 제한
ui-container-folder = 디렉터리
ui-container-volume = 볼륨
ui-container-exited = { $time } 전 종료
ui-container-exit-code =
    { $code ->
       *[other] { $time } 전 종료(코드 { $code })
    }
ui-container-paused = 일시 정지됨
ui-container-starting-again = 재시작 중
ui-container-created-state = 생성됨
ui-container-denied-user = { $user } 계정은 Docker에 접근할 수 없습니다
ui-container-denied-hint = 비밀번호 없는 sudo도 사용할 수 없습니다. { $user } 계정을 docker 그룹에 추가한 후 다시 연결하세요. 그룹 구성원은 root 권한을 받습니다.
ui-container-no-config = 이 프로젝트에 사용 가능한 Compose 구성 파일이 없습니다.
ui-container-denied = 권한이 없습니다
ui-container-details = 세부 정보
ui-container-down = Docker 서비스가 실행 중이 아닙니다
ui-container-driver = 드라이버
ui-container-empty = 이 호스트에 컨테이너가 없습니다
ui-container-empty-hint = 기존 이미지로 컨테이너를 만들거나 먼저 이미지를 가져오세요.
ui-container-enter = 컨테이너 터미널 열기
ui-container-enter-after = 생성 후 터미널 열기
ui-container-env = 환경 변수
ui-container-failed = 연결 실패
ui-container-follow = 최신 로그 따라가기
ui-container-forward = 포트 포워딩
ui-container-frequency = 2초마다 새로 고침
ui-container-health = 상태 확인
ui-container-healthy = 정상
ui-container-hide = 가리기
ui-container-name = 이름
ui-container-memory = 메모리
ui-container-image = 이미지
ui-container-images = 이미지
ui-container-install = 설치 안내 보기
ui-container-levels = 모든 로그 수준
ui-container-location = 위치
ui-container-logs = 로그
ui-container-missing = { $host }에 Docker가 설치되지 않았습니다
ui-container-mount-map = 마운트 · 볼륨 또는 호스트 경로 → 컨테이너 경로
ui-container-mounted = 마운트 대상
ui-container-mounts = 마운트
ui-container-networks = 네트워크
ui-container-new-version = 새 버전 가져오기
ui-container-no-health = 상태 확인 없음
ui-container-port-map = 포트 매핑 · 호스트 포트 → 컨테이너 포트
ui-container-ports = 포트
ui-container-preview = { $host }에서 실행할 명령
ui-container-projects = Compose 프로젝트
ui-container-prune = 태그 없는 이미지 정리…
ui-container-pulling = 가져오는 중…
ui-container-readonly = 읽기 전용
ui-container-repo = 저장소:태그
ui-container-repull = 다시 가져오기
ui-container-resources = 리소스
ui-container-restart = 재시작 정책
ui-container-restarts = 재시작 횟수
ui-container-reveal = 표시
ui-container-run-image = 이미지로 컨테이너 생성
ui-container-scope = 범위
ui-container-search-logs = 로그 검색
ui-container-size = 크기
ui-container-standalone = 독립 컨테이너
ui-container-status = 상태
ui-container-stop-pull = 가져오기 중지
ui-container-unmounted = 마운트 안 됨
ui-container-unused = 사용 안 함
ui-container-update = 새 이미지 가져오기
ui-container-uptime = 가동 시간
ui-container-use = 사용량
ui-container-used = 사용 중
ui-container-users = 이 이미지를 사용하는 컨테이너
ui-container-view-compose = Compose 파일 보기
ui-container-volumes = 볼륨

containers-invalid-resource = 이름을 입력하세요. 각 필드는 4096바이트 이내의 한 줄이어야 합니다.
containers-create-volume = 볼륨 생성
containers-create-network = 네트워크 생성
containers-prune-system = 미사용 리소스 정리
containers-system-title = 사용하지 않는 Docker 리소스를 정리하시겠습니까?
containers-system-body = 중지된 컨테이너의 변경 사항과 로그를 포함해 아래 리소스가 영구 삭제됩니다. 볼륨과 태그가 있는 이미지는 유지됩니다. 예상 확보 공간은 { $size }이며 공유 레이어로 인해 줄어들 수 있습니다.
containers-system-stopped = 중지된 모든 컨테이너
containers-system-networks = 컨테이너가 사용하지 않는 네트워크
containers-system-images = 태그 없는 이미지
containers-system-cache = 미사용 빌드 캐시
ui-container-image-created = 이미지 생성 시각
ui-container-command = 시작 명령
ui-container-architecture = 아키텍처
ui-container-layers = 레이어 수
ui-container-default-command = 기본 명령
ui-container-workdir = 작업 디렉터리
ui-container-subnet = 서브넷
ui-container-optional-subnet = 서브넷(선택 사항)
ui-container-gateway = 게이트웨이

ai-tier-read-only = 읽기 전용
ai-tier-full = 명령 실행
ai-port-in-use =
    { $port ->
       *[other] 포트 { $port } 사용 중입니다. 다른 MCP 포트를 선택하세요.
    }
ai-mcp-failed = MCP 서버를 시작하지 못했습니다.
ai-socket-failed = 명령줄 서비스를 시작하지 못했습니다.
ai-invalid-id = 선택한 항목의 ID가 잘못되었습니다.

ui-ai-settings = AI 연동 및 액세스 키
ui-ai-keys = 액세스 키
ui-ai-calls = 호출 기록
ui-ai-clients = 클라이언트 설정
ui-ai-services = 로컬 서비스
ui-ai-mcp = MCP 서버
ui-ai-cli = 명령줄 서비스
ui-ai-port = MCP 포트
ui-ai-port-hint = 1~65535 범위의 포트를 입력하세요.
ui-ai-open = AI 열기
ui-ai-local = 로컬 전용 · 잠금 해제 후 도구 사용 가능
ui-ai-listening = 수신 중
ui-ai-stopped = 수신 안 함
ui-ai-new = 새 액세스 키
ui-ai-edit = 액세스 키 편집
ui-ai-all = 전체
ui-ai-active = 활성화됨
ui-ai-inactive = 비활성
ui-ai-tier = 권한
ui-ai-scope = 허용 범위
ui-ai-future = 미래의 날짜와 시간을 선택하세요.
ui-ai-expires = 만료일
ui-ai-last = 마지막 사용
ui-ai-count = 호출
ui-ai-never = 만료 없음
ui-ai-expired = 만료됨
ui-ai-revoked = 철회됨
ui-ai-revoke = 철회
ui-ai-revoke-title = “{ $name }”을(를) 철회하시겠습니까?
ui-ai-revoke-note = 키가 영구 비활성화되고 클라이언트 연결이 끊깁니다.
ui-ai-details = 키 세부 정보
ui-ai-key = 액세스 키
ui-ai-read = 호스트, 지표, 파일, 서비스 및 컨테이너 보기
ui-ai-run = 로그인 사용자 권한으로 임의 명령을 실행하고 파일을 씁니다.
ui-ai-groups = 그룹
ui-ai-hosts = 호스트
ui-ai-group-note = 이 그룹의 새 호스트에도 자동으로 권한이 부여됩니다.
ui-ai-groups-note = 이 그룹과 하위 그룹의 새 호스트도 자동으로 허용됩니다.
ui-ai-expires-on = 만료일 { $date }
ui-ai-until = { $date }까지
ui-ai-run-as = 로그인 사용자 { $user } 권한으로 임의 명령을 실행하고 파일을 씁니다.
ui-ai-selected =
    { $n ->
       *[other] 선택 { $n }개
    }
ui-ai-created = 액세스 키 생성됨
ui-ai-once = 지금 키를 복사하세요. 이 윈도우를 닫으면 다시 볼 수 없습니다.
ui-ai-config = MCP 구성
ui-ai-copy-config = MCP 구성 복사
ui-ai-copy-env = 환경 변수 복사
ui-ai-env = 환경 변수
ui-ai-time = 시간
ui-ai-host = 호스트
ui-ai-tool = 작업
ui-ai-args = 인수
ui-ai-result = 결과
ui-ai-duration = 소요 시간
ui-ai-note = 인수는 기록하며 명령 출력은 저장하지 않습니다.
ui-ai-completed = 성공
ui-ai-denied = 거부됨
ui-ai-timeout = 시간 초과
ui-ai-cancelled = 취소됨
ui-ai-unknown = 원격 상태 알 수 없음
ui-ai-failed = 실패
ui-ai-empty = 일치하는 기록 없음
ui-ai-no-keys = 액세스 키 없음
ui-ai-clear = 기록 지우기
ui-ai-clear-title = 모든 호출 기록을 지우시겠습니까?
ui-ai-clear-note = 필터로 숨겨진 행을 포함해 기록된 모든 호출과 인수를 삭제합니다.
ui-ai-paused = 접근 일시 정지됨
ui-ai-resume = 접근 재개
ui-ai-resume-title = 호스트 설정 변경 후 접근을 재개하시겠습니까?
ui-ai-resume-note = “{ $key }” 키로 “{ $host }”에 다시 접근할 수 있게 됩니다. 먼저 새 호스트 설정을 확인하세요.
ui-ai-move-title = 이 키에 접근 권한을 부여하시겠습니까?
ui-ai-move-note = 이 그룹에 호스트를 추가하면 다음 키에 접근 권한이 부여됩니다. { $keys }
ui-ai-move = 계속
ui-ai-cli-tool = 명령줄 도구
ui-ai-install-cli = 명령줄 도구 설치
ui-ai-install-skill = 스킬 설치
ui-ai-install-other = 디렉터리 선택…
ui-ai-installed = 설치됨
    .windows = 설치됨. 새로 연 터미널에서 적용됩니다.
ui-ai-admin = 터미널에서 이 명령을 실행해 도구를 설치하세요. 대상 경로의 기존 파일은 교체됩니다.
ui-ai-overwrite-title = 기존 SKILL.md를 교체하시겠습니까?
ui-ai-overwrite-note = 변경한 내용까지 기존 파일 전체를 덮어씁니다.
ui-ai-overwrite = 대치
ui-ai-setup-mcp = MCP 서버를 켜고 키를 만드세요. 생성 창에서 Claude Code 명령 또는 Codex의 config.toml 섹션을 복사하세요.
ui-ai-setup-cli = 명령줄 서비스를 켜고 키 생성 시 표시된 줄로 AI 도구 환경에 ROKAN_KEY를 설정하세요.
ui-ai-skill = 기본 설치 경로는 ~/.agents/skills/rokan/입니다. Claude Code는 ~/.claude/skills를 읽습니다. 필요하면 ‘디렉터리 선택…’에서 지정하세요.
    .windows = 기본 설치 경로는 ~\.agents\skills\rokan\입니다. Claude Code는 ~\.claude\skills를 읽습니다. 필요하면 ‘디렉터리 선택…’에서 지정하세요.
ui-ai-copied = 복사됨
ai-env-changed = 원본 파일이 변경되었거나 사용할 수 없습니다. 휴지통으로 옮기기 전에 다시 가져오세요.
    .windows = 원본 파일이 변경되었거나 사용할 수 없습니다. 휴지통으로 옮기기 전에 다시 가져오세요.
    .linux = 원본 파일이 변경되었거나 사용할 수 없습니다. 휴지통으로 옮기기 전에 다시 가져오세요.
ai-env-invalid-line =
    { $line ->
       *[other] { $line }행의 환경 변수 할당이 잘못되었습니다.
    }
ai-tool-secrets = 플랫폼 보안 비밀 목록 보기
ai-tool-secret-env = 보안 비밀로 로컬 실행
ui-ai-platform-cloudflare = Cloudflare
ui-ai-platform-aws = AWS
ui-ai-platform-spaceship = Spaceship
ui-ai-platform-github = GitHub
ui-ai-platform-other = 기타
ui-ai-secret-grant-note = 로컬 명령은 허용된 보안 비밀을 평문으로 읽을 수 있습니다. 읽기 전용 모드는 원격 실행을 제한합니다.
ui-ai-secrets = 플랫폼 보안 비밀
ui-ai-secret-new = 새 플랫폼 보안 비밀
ui-ai-secret-edit = 플랫폼 보안 비밀 편집
ui-ai-secret-empty = 플랫폼 보안 비밀 없음
ui-ai-secret-name-hint = 영문 소문자, 숫자, 하이픈으로 1~63자를 입력하세요. 하이픈으로 시작할 수 없습니다.
ui-ai-secret-name = 이름
ui-ai-secret-platform = 플랫폼
ui-ai-secret-vars = 변수
ui-ai-secret-keys = 허용된 액세스 키
ui-ai-secret-note = 메모
ui-ai-secret-var-hint = 영문 대문자, 숫자, 밑줄로 고유한 이름을 지정하세요. 첫 글자는 대문자 또는 밑줄이어야 합니다.
ui-ai-secret-var-name = 변수 이름
ui-ai-secret-value = 값
ui-ai-secret-add-var = 변수 추가
ui-ai-secret-show = 표시
ui-ai-secret-hide = 가리기
ui-ai-secret-copy = 복사
ui-ai-secret-import = .env에서 가져오기…
ui-ai-secret-preview = 변수 미리 보기
ui-ai-secret-plaintext = 원본 파일에 평문이 남아 있습니다
ui-ai-secret-trash = 휴지통으로 이동
    .windows = 휴지통으로 이동
    .linux = 휴지통으로 이동
ui-ai-secret-delete = 보안 비밀 삭제
ui-ai-secret-delete-note = 이 보안 비밀의 모든 변수가 영구 삭제됩니다.
ui-ai-secret-delete-title = 보안 비밀 “{ $name }”을(를) 삭제하시겠습니까?
ui-ai-secret-delete-impact = 다음 액세스 키로 이 보안 비밀에 접근할 수 없게 됩니다.
ai-tool-hosts = 호스트 목록 보기
ai-tool-stats = 지표 보기
ai-tool-ls = 디렉터리 목록 보기
ai-tool-cat = 파일 읽기
ai-tool-services = 서비스 목록 보기
ai-tool-service-logs = 서비스 로그 보기
ai-tool-containers = 컨테이너 목록
ai-tool-container-logs = 컨테이너 로그 보기
ai-tool-put = 파일 쓰기
ai-unknown-tool = 알 수 없는 도구
ai-exit-code =
    { $code ->
       *[other] 종료 코드 { $code }
    }
ai-exit-unknown = 종료 코드 알 수 없음
ui-ai-mcp-off = MCP 구성을 받으려면 MCP 서버를 켜세요.
ui-ai-import-note = 선택한 그룹에 호스트를 가져오면 다음 키에 접근 권한이 부여됩니다. { $keys }
ai-host-count =
    { $n ->
       *[other] 호스트 { $n }개
    }
ai-duration =
    { $seconds ->
       *[other] { $seconds }초
    }
ai-reason-scope = 허용 범위 밖
ai-reason-locked = 잠김
ai-reason-ambiguous = 여러 호스트 일치
ai-reason-busy = 동시 실행 한도 도달
ai-reason-login = 대화형 로그인 필요
ai-reason-untrusted = 신뢰하지 않는 호스트 키
ai-reason-size = 크기 제한 초과
ai-reason-arguments = 잘못된 인수
ai-reason-remote = 원격 오류
ai-reason-internal = 내부 오류
ai-desktop = 데스크톱
ai-desktop-none = 허용 안 함
ai-desktop-view = 보기만
ai-desktop-control = 보기 및 조작
ai-desktop-none-note = 화면을 캡처하거나 창을 읽을 수 없습니다
ai-desktop-view-note = 화면 캡처, 창 목록 보기, 버튼과 텍스트 읽기
ai-desktop-control-note = 보기에 더해 클릭, 텍스트 입력, 창 열기와 닫기
ai-desktop-warning = 화면 내용은 AI 클라이언트로 전송되며 민감한 정보가 포함될 수 있습니다.
ai-desktop-hosts-note = “AI의 데스크톱 사용 허용”이 켜진 호스트에만 적용됩니다
ai-desktop-needs-run = “명령 실행” 권한이 필요합니다
ai-can-run = 임의 명령 실행, 파일 쓰기
ai-can-view-desktop = 데스크톱 보기: 화면 캡처, 창 읽기
ai-can-control-desktop = 데스크톱 조작: 클릭, 텍스트 입력
ai-tool-windows = 창 목록 보기
ai-tool-screenshot = 화면 캡처
ai-tool-elements = 화면 요소 읽기
ai-tool-wait = 화면 변화 대기
ai-tool-click = 클릭
ai-tool-type = 텍스트 입력
ai-tool-key = 단축키 누르기
ai-tool-scroll = 스크롤
ai-tool-drag = 드래그
ai-tool-hover = 포인터 이동
ai-tool-window = 창 관리
ai-tool-clipboard = 클립보드 사용
ai-tool-notify = 알림 보내기
ai-tool-desktop = 데스크톱 예약
ai-tool-job = 백그라운드 작업
ai-desktop-characters = { $n }자
ai-desktop-element = 버튼
ai-desktop-elements = 요소 { $n }개
ai-desktop-screen = 전체 화면
ai-desktop-region = 화면 일부
ai-desktop-halted = 중지됨
ai-action-open = 열기
ai-action-front = 맨 앞으로 이동
ai-action-move = 이동
ai-action-minimize = 최소화
ai-action-maximize = 최대화
ai-action-restore = 복원
ai-action-close = 닫기
ai-action-read = 읽기
ai-action-write = 쓰기
ai-action-status = 상태 확인
ai-action-reserve = 예약
ai-action-release = 반환
ai-job-running = 실행 중
ai-job-stopped = 중지됨
ai-job-may-run = 명령이 아직 실행 중일 수 있음
ai-job-lost = 연결 끊김
ai-reason-person = 다른 사람이 사용 중
ai-reason-screen-locked = 화면 잠김
ai-reason-admin-window = 관리자 창
ai-reason-no-desktop = 데스크톱 권한 없음
ai-reason-host-denied = 호스트에서 허용 안 됨
ai-reason-stopped = 호스트에서 중지됨
ai-reason-desktop-busy = 다른 AI가 사용 중
ai-reason-admin-prompt = 관리자 확인 대기 중
ai-reason-unreachable = 데스크톱에 접근할 수 없음
ai-reason-element-gone = 요소가 더 이상 유효하지 않음
ai-reason-window-gone = 창이 닫힘
ai-reason-window-moved = 창이 이동됨
ai-reason-window-minimized = 창이 최소화됨
ai-reason-covered = 창이 가려짐
ai-reason-input-ignored = 프로그램이 입력을 받지 않음
ai-reason-not-responding = 프로그램이 응답하지 않음
ai-reason-program-missing = 프로그램을 찾을 수 없음
ai-reason-file-missing = 파일을 찾을 수 없음
ai-reason-clipboard = 클립보드 내용이 보호됨
ai-reason-helper = 데스크톱 도우미가 실행 중이 아님
ui-ai-status =
    { $keys ->
       *[other] 액세스 키 { $keys }개 · 오늘 호출 { $calls }회
    }

manage-needs-update = 에이전트 업데이트 필요
manage-mac-unsupported = macOS에서는 서비스 관리, 시스템 로그, 방화벽, 보안, 사이트 및 인증서를 아직 사용할 수 없습니다
manage-user-unavailable = 사용자 서비스 관리자를 사용할 수 없습니다
manage-unavailable = 관리 연결을 사용할 수 없습니다
manage-firewall-ssh-lockout =
    { $port ->
       *[other] 현재 SSH 연결의 포트 { $port }을(를) 허용하는 규칙입니다. 삭제로 새 연결이 차단되면 60초 안에 자동 복원됩니다.
    }
manage-firewall-ssh-lockout-replace =
    { $port ->
       *[other] 현재 SSH 연결의 포트 { $port }을(를) 허용하는 규칙입니다. 편집으로 새 연결이 차단되면 60초 안에 자동 복원됩니다.
    }
manage-firewall-reverted = 이 호스트에 새 SSH 연결을 설정하지 못해 변경을 되돌렸습니다.
manage-firewall-reverted-others = 이 호스트에 새 SSH 연결을 설정하지 못해 그동안 적용된 다른 변경 사항도 함께 되돌렸습니다.
manage-firewall-revert-failed = 방화벽 규칙을 복원하지 못했습니다. 연결을 유지한 채 방화벽을 확인하세요.
manage-firewall-not-applied = 방화벽 변경 사항이 적용되지 않았습니다.
manage-firewall-conflict = 방화벽 규칙이 변경되었습니다. 목록을 새로 고치세요.
manage-firewall-invalid = 방화벽 규칙 또는 요청이 잘못되었습니다.
manage-firewall-add = 규칙 추가
manage-firewall-replace = 규칙 편집
manage-firewall-delete = 규칙 삭제
manage-firewall-enable = 방화벽 켜기
manage-firewall-disable = 방화벽 끄기
manage-firewall-retry = 복원 재시도
manage-firewall-allow = 허용
manage-firewall-deny = 거부
manage-firewall-reject = 응답 후 거부
manage-firewall-limit = 속도 제한
manage-firewall-drop = 폐기
manage-firewall-all = 전체
manage-firewall-source = 출발지 { $source }
manage-firewall-scan = 스캔 출발지
manage-firewall-database = 내부 데이터베이스
manage-firewall-backup-ssh = 예비 SSH 포트
manage-busy = 에이전트 사용 중
ui-manage-binary-log = 바이너리 파일은 표시할 수 없습니다.
manage-timeout = 작업 시간 초과
manage-invalid = 잘못된 일정 또는 요청
manage-conflict = 예약 작업이 변경되었습니다. 다시 불러오세요.
manage-changed = 호스트 상태가 변경되었습니다. 페이지를 새로 고치세요.
manage-not-found = 항목을 찾을 수 없습니다
manage-start = 시작
manage-stop = 중지
manage-restart = 다시 시작
manage-reload = 다시 불러오기
manage-enable = 활성화
manage-disable = 비활성화
manage-field-newline = 명령과 주석에 줄 바꿈을 사용할 수 없습니다
manage-enable-timer = 타이머 활성화
manage-disable-timer = 타이머 비활성화
manage-run = 지금 한 번 실행
manage-save = 예약 작업 저장
manage-rollback = 이 버전으로 되돌리기…
manage-sync-orders = 주문 동기화
activity-management-done = { $name } · { $action } · { $target } · 완료
activity-management-failed = { $name } · { $action } · { $target } · 실패

ui-manage-services = 서비스
ui-manage-cron = 예약 작업
ui-manage-logs = 로그
ui-manage-all = 전체
ui-manage-checking = 에이전트 확인 중…
manage-last-connected = 마지막 연결 { $when }. 서비스, 예약 작업 및 로그를 관리하려면 연결하세요.
manage-denied = 이 계정에는 아직 에이전트 사용 권한이 없습니다
manage-denied-note = 다른 계정이 { $name }에 에이전트를 설치했습니다. 관리 페이지를 사용하려면 이 계정에 권한을 부여하세요.
manage-no-init = { $name }에서 systemd를 사용하지 않아 에이전트를 설치할 수 없으므로 관리 기능을 사용할 수 없습니다.
manage-not-connected = { $name } 연결 끊김
manage-not-installed = { $name }에 에이전트가 설치되지 않음
manage-mac-install-note = 에이전트로 이 Mac을 모니터링하고 예약 작업을 관리하며 로그 파일을 볼 수 있습니다.
manage-install-note = 에이전트가 서비스, 예약 작업 및 로그를 관리합니다.
ui-manage-install = 에이전트 설치
manage-unsupported = 이 호스트는 에이전트를 지원하지 않습니다
manage-terminal = 터미널 열기
manage-connect = 연결
ui-manage-running = 실행 중
ui-manage-failed = 실패
ui-manage-stopped = 중지됨
ui-manage-exited = 종료됨
ui-manage-enabled = 활성화됨
ui-manage-disabled = 비활성화됨
ui-manage-paused = 중지
ui-manage-static = 정적
ui-manage-manual = 수동
ui-manage-search-services = 서비스 검색
ui-manage-refresh = 5초마다 새로 고침
ui-manage-name = 이름
ui-manage-status = 상태
ui-manage-startup = 부팅 시 시작
ui-manage-description = 설명
ui-manage-system-services = 시스템 서비스
ui-manage-user-services = 사용자 서비스
ui-manage-stop-title = “{ $unit }”을(를) 중지하시겠습니까?
ui-manage-stop-service = 서비스 중지
ui-manage-disconnect-warning = 연결이 끊길 수 있음
ui-manage-ssh-stop-note = { $name }에서 새 SSH 연결을 받지 않습니다. 복구하려면 호스트 콘솔에 접근해야 합니다.
ui-manage-main-process = 주 프로세스
ui-manage-started = 시작 시각
ui-manage-memory = 메모리
ui-manage-unit-file = 유닛 파일
ui-manage-recent = 최근 로그
ui-manage-view-logs = 로그에서 보기
ui-manage-search-command = 명령 검색
ui-manage-new = 새 예약 작업
manage-cron-minute = 분
manage-cron-hour = 시
manage-cron-day = 일
manage-cron-month = 월
manage-cron-weekday = 요일
manage-cron-zero-step =
    { $index ->
       *[other] 필드 { $index }({ $name })의 간격은 양수여야 합니다. 현재 값 { $value }.
    }
manage-cron-reversed =
    { $index ->
       *[other] 필드 { $index }({ $name })의 범위가 반대입니다({ $value }).
    }
manage-cron-range =
    { $index ->
       *[other] 필드 { $index }({ $name })는 { $range } 범위여야 합니다. 현재 값 { $value }.
    }
ui-manage-failed-action = 작업 실패 — { $action }
ui-manage-user-cron = 현재 사용자 { $user }의 crontab
ui-manage-root-cron = root의 crontab
ui-manage-last-change = Rokan에서 마지막 변경 { $time }
ui-manage-tomorrow = 내일
ui-manage-journal-loaded =
    { $count ->
       *[other] 최근 { $count }줄 표시 중 · 위로 스크롤하여 이전 로그 보기
    }
ui-manage-file-loaded = 마지막 { $size } 불러옴 · 위로 스크롤하여 이전 내용 보기
ui-manage-edit = 예약 작업 편집
ui-manage-pause = 일시 정지
ui-manage-resume = 재개
ui-manage-delete = 예약 작업 삭제
manage-every-minutes =
    { $n ->
       *[other] { $n }분마다
    }
manage-every-hours =
    { $n ->
       *[other] { $n }시간마다 { $minute }분에 실행
    }
manage-daily = 매일 { $time }
manage-weekly = { $days } { $time }
manage-monthly =
    { $day ->
       *[other] 매월 { $day }일 { $time }
    }
manage-yearly = 매년 1월 1일 00:00
manage-reboot = 부팅 시
manage-day-range = { $start }~{ $end }
list-separator = { ", " }
manage-sun = 일
manage-mon = 월
manage-tue = 화
manage-wed = 수
manage-thu = 목
manage-fri = 금
manage-sat = 토
ui-manage-frequency = 빈도
ui-manage-minutes = 분 단위
ui-manage-hours = 시간 단위
ui-manage-every = 매
ui-manage-unit-minutes = 분
ui-manage-unit-hours = 시간
ui-manage-daily = 매일
ui-manage-weekly = 매주
ui-manage-monthly = 매월
ui-manage-yearly = 매년(1월 1일 00:00)
ui-manage-custom-frequency = 사용자 지정
ui-manage-minute = 분
ui-manage-day = 매월 일자
ui-manage-time = 시간
ui-manage-weekdays = 요일
ui-manage-expression = 일정 표현식
ui-manage-expression-hint = 분 시 일 월 요일 또는 @reboot, @hourly, @daily, @weekly, @monthly, @yearly
ui-manage-expression-error = 잘못된 일정 표현식
ui-manage-command = 명령
ui-manage-user = 사용자
ui-manage-current-user = 현재 사용자
ui-manage-next = 다음 실행
ui-manage-next-three = 다음 3회 실행
ui-manage-timers = systemd 타이머
ui-manage-last-result = 마지막 결과
ui-manage-related-service = 연결된 서비스
ui-manage-schedule = 일정
ui-manage-source = 원본
ui-manage-comment = 주석
ui-manage-comment-hint = 바로 윗줄에 #으로 시작
ui-manage-save-note = 저장 전 현재 crontab 자동 백업
ui-manage-backups = 백업 및 롤백
ui-manage-backup-time = 백업 시각
ui-manage-changes = 줄 수 변경
ui-manage-backup-note = 최근 백업 5개를 유지합니다. 저장 및 롤백 전에 매번 현재 내용을 백업합니다.
ui-manage-journal = 저널
ui-manage-log-files = 로그 파일
ui-manage-all-services = 모든 서비스
ui-manage-all-levels = 모든 수준
ui-manage-quarter-hour = 15분
ui-manage-hour = 1시간
ui-manage-today = 오늘
ui-manage-custom = 사용자 지정…
ui-manage-keyword = 키워드 필터링
ui-manage-follow = 최신 로그 따라가기
ui-manage-earlier = 이전 항목 불러오기
ui-manage-filter-file = 파일 이름으로 필터링
ui-manage-size = 크기
ui-manage-modified = 수정일
ui-manage-compressed = 압축됨
ui-manage-no-read = 읽기 권한 없음
ui-manage-compressed-hint = 압축된 순환 로그 파일은 목록에 표시되지만 아직 열 수 없습니다.
manage-connect-note = 서비스, 예약 작업 및 로그를 관리하려면 연결해야 합니다.
ui-manage-journal-empty = 이 기간과 수준에 해당하는 로그가 없습니다
manage-unsupported-note = 이 연결에서는 에이전트를 사용할 수 없습니다. 호스트의 SSH 포워딩이 꺼져 있거나 지원되지 않는 시스템일 수 있습니다.
ui-manage-restart-title = “{ $unit }”을(를) 다시 시작하시겠습니까?
ui-manage-disable-title = “{ $unit }”의 부팅 시 자동 시작을 끄시겠습니까?
ui-manage-stop-note = 다시 시작할 때까지 서비스를 사용할 수 없습니다. 시작 설정은 유지됩니다.
ui-manage-nginx-note = nginx를 다시 시작할 때까지 사이트와 리버스 프록시를 사용할 수 없습니다. 시작 설정은 유지됩니다.
ui-manage-restart-note = 서비스 재시작 시 기존 연결이 잠시 끊길 수 있습니다.
ui-manage-disable-note = 부팅 시 서비스가 자동으로 시작되지 않습니다. 현재 상태는 유지됩니다.
ui-manage-restart-service = 서비스 재시작
ui-manage-disable-service = 자동 시작 끄기
ui-manage-delete-title = 이 예약 작업을 삭제하시겠습니까?
ui-manage-rollback-title = { $time } 백업으로 복원하시겠습니까?
ui-manage-restore = 롤백
ui-manage-truncated = 일부 결과만 표시
ui-manage-file-gap = 로그 파일이 변경되었거나 항목이 누락되어 끝에서 다시 불러왔습니다.
ui-manage-gap = 일부 로그 항목이 누락되었습니다. 새로 고쳐 다시 불러오세요.
ui-manage-since = 시작
ui-manage-until = 종료
ui-manage-previous = 이전 일치 항목
ui-manage-next-match = 다음 일치 항목
ui-manage-load-error = 읽을 수 없음
ui-manage-no-backups = 백업 없음
ui-manage-end-follow = 따라가기 중지
ui-manage-search-file = 파일 내용 검색

bench-title = 벤치마크
bench-local = 이 Mac
    .windows = 이 PC
    .linux = 이 컴퓨터
bench-host = 호스트
bench-single = CPU 싱글 코어
bench-multi = CPU 멀티 코어
bench-memory = 메모리 대역폭
bench-disk = 디스크
bench-write = 순차 쓰기
bench-read = 순차 읽기
bench-random = 4 KiB 임의 읽기
bench-net-down = 다운로드
bench-net-up = 업로드
bench-latency = 지연 시간
bench-latency-timeout = 시간 초과
bench-net-dns = 실패 · DNS 조회 오류
bench-net-connect = 실패 · 연결 불가
bench-net-tls = 실패 · TLS 핸드셰이크 오류
bench-net-http = 실패 · 잘못된 HTTP 응답
bench-net-timeout = 실패 · 시간 초과
bench-net-unsupported = 실패 · 네트워크 테스트 불가
bench-region-cf = 가장 가까운 Cloudflare
bench-region-us-west = 미국 서부
bench-region-us-east = 미국 동부
bench-region-eu = 프랑크푸르트
bench-region-tokyo = 도쿄
bench-region-singapore = 싱가포르
bench-region-hongkong = 홍콩
bench-region-hangzhou = 항저우
bench-region-beijing = 베이징
bench-region-shenzhen = 선전
bench-skip-file-limit = 임시 파일이 프로세스의 파일 크기 제한을 초과해 건너뜀
bench-skip-space-short = 건너뜀 · 공간 부족
bench-skip-memory-short = 건너뜀 · RAM 디스크
bench-skip-overlay-short = 건너뜀 · 오버레이
bench-skip-network-short = 건너뜀 · 네트워크
bench-skip-unwritable-short = 건너뜀 · 읽기 전용
bench-skip-file-limit-short = 건너뜀 · 파일 제한
bench-skip-space = 여유 공간 부족으로 건너뜀
bench-skip-memory = 메모리 기반 디스크라 건너뜀
bench-skip-overlay = 오버레이 파일 시스템의 디렉터리라 건너뜀
bench-skip-network = 네트워크 또는 FUSE 볼륨의 디렉터리라 건너뜀
bench-skip-unwritable = 디렉터리에 쓸 수 없어 건너뜀
bench-busy = 이 호스트에서 이미 벤치마크를 실행 중입니다.
bench-failed = 벤치마크를 완료하지 못했습니다.
bench-save-failed = 벤치마크 결과를 저장하지 못했습니다.
bench-cpu-parts =
    { $integer ->
       *[other] 정수 { $integer } · Deflate { $deflate } · SHA-256 { $sha } · 행렬 { $matrix }
    }
bench-logical =
    { $count ->
       *[other] 논리 코어 { $count }개
    }
ui-bench-open = 벤치마크…
ui-bench-compare = 비교…
ui-bench-runs =
    { $count ->
       *[other] { $count }
    }
ui-bench-running = 벤치마크 중
ui-bench-unsupported = 이 운영 체제에서는 벤치마크를 사용할 수 없습니다
ui-bench-install = 벤치마크를 실행하려면 에이전트를 설치하세요
ui-bench-offline = 연결 후 벤치마크 실행
ui-bench-old = 이전 버전
ui-bench-single =
    { $score ->
       *[other] 싱글 { $score }
    }
ui-bench-multi =
    { $score ->
       *[other] 멀티 { $score }
    }
ui-bench-title = { $name } 벤치마크
ui-bench-warning = 약 20초간 CPU와 디스크 사용률이 최고치에 달해 서비스가 느려질 수 있습니다. 디스크 테스트는 256 MB 임시 파일을 쓰고 완료 후 삭제합니다.
ui-bench-items = 테스트 항목
ui-bench-warning-net = 약 35초간 CPU와 디스크 사용률이 최고치에 달해 서비스가 느려질 수 있습니다. 디스크 테스트는 256 MB 임시 파일을 쓰고 완료 후 삭제합니다. 네트워크 테스트는 Cloudflare 속도 측정 서비스와 여러 지역 테스트 서버에 연결합니다.
ui-bench-latency = 지연 시간(TCP 연결 3회 중앙값)
ui-bench-latency-region = 지연 시간 · { $region }
ui-bench-latency-cf = 지연 시간 · Cloudflare
ui-bench-dir = 디스크 테스트 디렉터리
ui-bench-dir-note = 테스트할 디스크의 디렉터리 선택
ui-bench-free = { $size } 사용 가능
ui-bench-start = 벤치마크 시작
ui-bench-stop = 벤치마크 취소
ui-bench-wait = 대기
ui-bench-complete = 완료
ui-bench-progress =
    { $seconds ->
       *[other] 약 { $seconds }초 남음 · 모니터링은 계속하며 이 호스트의 경고는 일시 정지됨
    }
ui-bench-result = 벤치마크 결과 · { $name }
ui-bench-version = 점수 버전 { $version }
ui-bench-item = 항목
ui-bench-current = 이번
ui-bench-previous = 이전
ui-bench-change = 변화
ui-bench-ratio = 멀티 코어 배율
ui-bench-excluded = { $date } 실행 결과는 점수 버전이 달라 제외되었습니다.
ui-bench-copy = 텍스트로 복사
ui-bench-comparison = 벤치마크 비교
ui-bench-hosts =
    { $count ->
       *[other] 호스트 { $count }개
    }
ui-bench-mismatch = 이전 점수 버전
ui-bench-empty = 결과 없음
ui-bench-latest = 점수 버전 { $version }의 최신 결과만 비교합니다.
ui-bench-rerun = 비교하려면 점수 버전이 다른 호스트에서 벤치마크를 다시 실행하세요.

manage-cert-renew = 갱신
manage-cert-test = 갱신 테스트
manage-cert-force = 강제 갱신
manage-cert-renewed = 인증서를 갱신했습니다.
manage-cert-renewed-days =
    { $days ->
       *[other] 인증서를 갱신했습니다. 새 인증서는 { $days }일 후 만료됩니다.
    }
manage-cert-not-due = 아직 인증서 갱신 시기가 아닙니다.
manage-cert-passed = 갱신 테스트를 통과했습니다.
manage-cert-exit =
    { $code ->
       *[other] 갱신 실패(종료 코드 { $code }).
    }
manage-cert-failed = 갱신 실패.
manage-cert-timeout =
    10분이 지나 갱신이 중지되었습니다.
    인증서에 후크가 설정된 경우 해당 서비스가 재개되었는지 확인하세요.
manage-cert-reloaded = nginx를 다시 불러왔습니다. 사이트에서 새 인증서를 사용 중입니다.
manage-cert-not-running = nginx가 중지되어 있습니다. 다음 시작 시 새 인증서를 사용합니다.
manage-cert-reload-failed = nginx 다시 불러오기 실패({ $reason }). 사이트는 기존 인증서를 사용 중입니다. nginx 구성을 확인한 뒤 서비스에서 다시 불러오세요.
cert-alert-soon =
    { $days ->
       *[other] { $domain } 인증서가 { $days }일 후 만료됩니다.
    }
cert-alert-expired = { $domain } 인증서가 만료되었습니다.
ui-cert-hooks-note = 갱신 시 인증서에 설정된 후크가 실행되어 사이트가 잠시 중단될 수 있습니다.
ui-cert-standalone-note = 독립 실행형 검증에는 빈 포트가 필요합니다. 갱신 중 사이트가 잠시 중단될 수 있습니다.
ui-cert-unmanaged = certbot이 관리하는 인증서가 아니므로 여기서 갱신할 수 없습니다.
ui-cert-missing = 호스트에 certbot 실행 파일이 없어 갱신할 수 없습니다.
ui-cert-notice = 인증서 만료 경고

ui-fw = 방화벽
ui-fw-action = 동작
ui-fw-listener = 수신 대기
ui-fw-any = 모두
ui-fw-current = 현재 연결
ui-fw-raw = 원문
ui-fw-zone = 기본 영역 { $zone }
ui-fw-policy = 기본값 · 인바운드 { $incoming } · 아웃바운드 { $outgoing }
ui-fw-order = 순서대로 처음 일치하는 규칙을 적용합니다.
ui-fw-docker = Docker가 공개한 포트는 이 규칙으로 제한되지 않습니다.
ui-fw-cloud = 클라우드 보안 그룹 및 상위 라우터 규칙은 표시되지 않습니다.
ui-fw-missing-detail = Rokan은 이 방화벽을 통해 포트 규칙을 관리하며 nftables나 iptables를 직접 변경하지 않습니다. 설치 직후 방화벽은 꺼진 상태입니다.
ui-fw-zones =
    { $count ->
       *[other] 다른 활성 영역({ $count }개) — { $zones }. 여기서는 기본 영역만 관리합니다.
    }
ui-fw-masquerade = 마스커레이딩이 켜져 있으며 여기서는 관리할 수 없습니다.
ui-fw-sources = 이 영역의 출발지 바인딩은 여기서 관리할 수 없습니다.
ui-fw-interfaces = 이 영역의 네트워크 인터페이스 바인딩은 여기서 관리할 수 없습니다.
ui-fw-differs = 임시 규칙으로 인해 실행 중인 구성과 영구 구성이 다릅니다.
ui-fw-differs-detail = 실행 중인 규칙을 표시합니다. 변경 사항은 두 구성에 모두 적용됩니다.
ui-fw-builtins = 이 호스트의 기본 체인은 ufw가 관리합니다.
ui-fw-builtins-detail = 변경 사항을 되돌리거나 방화벽을 켜고 끄면 다른 프로그램이 추가한 규칙이 지워집니다.
ui-fw-stopped = firewalld가 중지되어 규칙이 적용되지 않습니다.
ui-fw-stopped-detail = firewalld가 중지된 동안에는 규칙을 읽을 수 없습니다.
ui-fw-off = 꺼져 있습니다. 다음 규칙은 적용되지 않습니다.
ui-fw-verifying = 연결 검증 중…
ui-fw-verifying-detail = { $change }. 검증 중에는 다른 변경을 할 수 없습니다.
ui-fw-change = { $action } “{ $rule }”
ui-fw-reverted = 적용 안 됨 — { $change }.
ui-fw-auto = 마지막 변경이 60초 안에 확인되지 않아 자동으로 되돌렸습니다.
ui-fw-unconfirmed = 확인 전에 마지막 변경을 되돌렸습니다.
ui-fw-others = 그동안의 다른 변경 사항도 되돌렸습니다.
ui-fw-unrestored = 마지막 방화벽 변경을 되돌리지 못했습니다.
ui-fw-failed-detail = 현재 규칙이 새 연결을 차단할 수 있습니다. 기존 연결을 유지한 채 터미널이나 호스트 콘솔에서 규칙을 확인하세요.
ui-fw-enable = 켜기…
ui-fw-disable = 끄기…
ui-fw-edit = 편집…
ui-fw-delete = 삭제…
ui-fw-add = 추가
ui-fw-port-empty = 비워 두면 모든 포트
ui-fw-port-hint = 단일, 범위(8000:8010) 또는 목록(80,443)
ui-fw-port-error = 1~65535 범위의 포트를 최대 15개 입력하세요.
ui-fw-range-error = 첫 포트는 마지막 포트보다 작아야 합니다.
ui-fw-source = 출발지
ui-fw-source-empty = 비워 두면 모든 출발지
ui-fw-source-hint = 주소 또는 네트워크(예 203.0.113.45 또는 10.0.0.0/8). 비워 두면 모든 출발지.
ui-fw-source-error = 잘못된 주소 또는 네트워크입니다.
ui-fw-position = 위치
ui-fw-first = 처음
ui-fw-last = 마지막
ui-fw-position-hint = 처음 일치하는 규칙을 적용합니다. 기본적으로 거부, 응답 후 거부 및 속도 제한 규칙이 우선합니다.
ui-fw-edit-hint = 편집한 규칙이 이 위치로 이동합니다.
ui-fw-optional = 선택 사항
ui-fw-comment-error = 주석은 하이픈으로 시작하거나 따옴표와 백슬래시를 포함할 수 없습니다.
ui-fw-comment-length = 주석은 제어 문자를 제외하고 최대 80자입니다.
ui-fw-verify-hint = 적용 후 SSH 연결을 확인합니다. 연결 실패 시 변경을 되돌립니다.
ui-fw-delete-title = 이 규칙을 삭제하시겠습니까?
ui-fw-any-source = 모든 출발지
ui-fw-summary = { $rule }.
ui-fw-delete-allow = { $rule }. 삭제하면 해당 출발지에서 이 포트로의 접근이 차단됩니다.
ui-fw-delete-other = { $rule }. 이 규칙은 더 이상 접근을 제한하지 않습니다.
ui-fw-edit-title = 변경 사항을 저장하시겠습니까?
ui-fw-force-delete = 그래도 삭제
ui-fw-force-edit = 그래도 편집
ui-fw-disable-title = { $host }의 방화벽을 끄시겠습니까?
ui-fw-disable-detail = 이 규칙의 모든 포트 제한이 해제됩니다. 규칙은 유지되며 언제든 다시 켤 수 있습니다.
ui-fw-firewalld-disable-detail = firewalld를 끄면 이 규칙의 포트 제한이 해제됩니다. 영구 설정은 유지되고 실행 중에만 적용된 규칙은 사라집니다.
ui-fw-enable-title = { $host }의 방화벽을 켜시겠습니까?
ui-fw-enable-detail =
    { $count ->
       *[other] 외부에서는 허용한 포트에만 접근할 수 있습니다. 현재 규칙은 { $count }개입니다.
    }
ui-fw-enable-missing =
    { $port ->
       *[other] 외부에서는 허용한 포트에만 접근할 수 있습니다. 현재 SSH 포트 { $port }을(를) 허용하는 규칙이 없습니다.
    }
ui-fw-enable-unknown = 외부에서는 허용한 포트에만 접근할 수 있습니다. 현재 SSH 포트를 확인하지 못했습니다. 허용 규칙을 확인하세요. 연결 실패 시 자동 복원됩니다.
ui-fw-enable-firewalld = firewalld 영구 구성으로 연결을 필터링합니다. 현재 SSH 포트가 차단되면 60초 안에 자동 복원됩니다.
ui-fw-allow-ssh =
    { $port ->
       *[other] SSH 포트 { $port }(TCP)도 허용
    }
ui-certs = 인증서
ui-cert-notice-hint = 호스트 연결 중 매일 인증서 만료일을 확인하고 만료가 임박하면 알립니다.
ui-cert-daily = 매일 만료일 확인
ui-cert-attention = 조치 필요
ui-cert-search = 도메인 검색
ui-cert-nginx = nginx 구성 /etc/nginx/nginx.conf
ui-cert-domains = 도메인
ui-cert-expiry = 만료일
ui-cert-issuer = 발급 기관
ui-cert-both = 둘 다
ui-cert-days =
    { $days ->
       *[other] { $days }일
    }
ui-cert-left =
    { $days ->
       *[other] { $days }일 후 만료
    }
ui-cert-expired = 만료됨
ui-cert-overdue =
    { $days ->
       *[other] { $days }일 전 만료
    }
ui-cert-soon = 만료 임박
ui-cert-urgent = 긴급
ui-cert-future = 아직 유효하지 않음
ui-cert-valid = 유효 기간
ui-cert-auto = 자동 갱신
ui-cert-no-job = 예약 작업을 찾을 수 없습니다
ui-cert-impossible = 사용 불가 · 인증 후크 없는 수동 검증
ui-cert-serial = 일련번호
ui-cert-fingerprint = SHA-256 지문
ui-cert-sites = 이 인증서를 사용하는 사이트
ui-cert-global = 전역
ui-cert-sites-note = nginx 구성에서 가져옴
ui-cert-unreadable = 읽을 수 없음
ui-cert-upload-time = 업로드 시각
ui-cert-file = 인증서
ui-cert-auth = 검증 방식
ui-cert-plugin = nginx 플러그인
ui-cert-hooks = 후크
ui-cert-no-test = 다른 인증 기관({ $issuer })의 인증서입니다. 갱신 테스트를 사용할 수 없습니다.
ui-cert-empty = 인증서를 찾을 수 없습니다
ui-cert-empty-detail = certbot 디렉터리(/etc/letsencrypt)와 nginx 구성에서 참조하는 인증서를 확인했습니다.
ui-cert-nginx-error = nginx 구성을 읽지 못해 참조된 인증서가 표시되지 않습니다.
ui-cert-line =
    { $line ->
       *[other] { $file }, { $line }행 — { $reason }
    }
manage-cert-syntax = 잘못된 구성 구문
manage-cert-many = 구성 파일이 너무 많습니다
manage-cert-deep = 구성 중첩이 너무 깊습니다
manage-cert-large = 파일이 너무 큽니다
ui-cert-regular = 일반 파일이 아닙니다
ui-cert-invalid = 인증서 파일이 아닙니다
manage-cert-unreadable = 파일을 읽을 수 없습니다
ui-cert-trouble = 읽을 수 없음 — { $reason }
ui-cert-renewing = 갱신 중…
ui-cert-running = 페이지를 떠나거나 연결을 끊어도 호스트에서 갱신이 계속됩니다.
ui-cert-refresh-failed = 인증서 새로 고침 실패 — { $reason }.
ui-cert-interrupted = 갱신이 중단되었습니다. 결과를 알 수 없습니다.
ui-cert-reattach = 갱신에 다시 연결
ui-cert-force = 강제 갱신…
ui-cert-truncated = 이전 출력은 생략하고 최신 출력만 표시합니다.
ui-cert-force-title = “{ $name }”을(를) 강제 갱신하시겠습니까?
ui-cert-force-detail =
    { $days ->
       *[other] 이 인증서는 { $days }일 후 만료됩니다. 인증 기관은 같은 도메인 집합의 요청 수를 제한합니다. 강제 갱신을 반복하면 일시적으로 거부될 수 있습니다.
    }

manage-site-name = 영문 소문자, 숫자, 점, 하이픈으로 1~63자를 입력하세요. 첫 글자는 영문자나 숫자여야 합니다.
manage-site-name-taken = 사이트 이름 또는 구성 파일 이름이 이미 사용 중입니다.
manage-site-domains = 도메인을 하나 이상 입력하세요.
manage-site-domain = “{ $value }”은(는) 올바른 도메인이 아닙니다.
manage-site-domain-taken =
    { $port ->
       *[other] { $domain }:{ $port }은(는) { $site }에서 이미 사용 중입니다.
    }
manage-site-listen = HTTP 또는 HTTPS를 켜세요. 둘 다 사용하면 서로 다른 포트를 지정하세요.
manage-site-port = 1~65535 범위의 포트를 입력하세요.
manage-site-port-busy =
    { $port ->
       *[other] { $process }에서 포트 { $port }을(를) 수신 중이므로 nginx가 사용할 수 없습니다.
    }
manage-site-proxies = 이 사이트 유형의 전달 규칙을 확인하세요.
manage-site-path = “{ $value }” 경로가 잘못되었습니다. /로 시작하세요.
manage-site-path-repeated = “{ $value }” 경로가 중복됩니다.
manage-site-target = http:// 또는 https://로 시작하는 올바른 대상을 입력하세요.
manage-site-root = 보호된 디렉터리 밖의 절대 경로를 입력하세요.
manage-site-root-missing = 사이트 디렉터리가 없습니다.
manage-site-index = 슬래시 없는 파일 이름을 하나 이상 입력하세요.
manage-site-redirect = 이 사이트 유형의 리디렉션 설정을 확인하세요.
manage-site-user = 사용자 이름 “{ $value }”이(가) 잘못되었거나 이미 사용 중입니다.
manage-site-user-password = { $value }의 비밀번호를 입력하세요.
manage-site-no-worker = nginx 작업자 그룹을 확인할 수 없어 접근 비밀번호를 켤 수 없습니다.
manage-site-limit = 속도는 1~10000, 버스트는 0~10000으로 입력하세요.
manage-site-custom = 사용자 지정 구성은 16 KiB 이하여야 합니다.
manage-site-cert = 인증서 또는 개인 키가 없습니다. 다른 인증서를 선택하세요.
manage-site-no-directory = 기본 구성에 conf.d 또는 sites-enabled가 포함되지 않아 사이트를 만들 수 없습니다.
manage-site-too-many = 도메인은 최대 100개, 전달 규칙, 리디렉션 및 사용자는 각각 최대 50개입니다.
manage-site-rejected = 구성 검증에 실패해 변경 사항을 되돌렸습니다.
manage-site-broken = 기존 nginx 구성 검증에 실패했습니다. 수정할 때까지 양식에서 변경할 수 없습니다.
manage-site-reload-failed = nginx 다시 불러오기에 실패해 변경 사항을 되돌렸습니다.
manage-site-restore-failed = nginx 구성을 복원하지 못했습니다. 파일을 확인하고 다시 시도하세요.
manage-site-invalid = 사이트 설정을 확인하세요.
manage-cert-invalid = 인증서를 저장하지 못했습니다.
manage-cert-chain = 인증서 체인을 분석할 수 없습니다. PEM 형식인지 확인하세요.
manage-cert-order = 인증서 체인 순서가 잘못되었습니다. 각 인증서 뒤에 발급자 인증서를 두세요.
manage-cert-expired = 인증서가 만료되었습니다.
manage-cert-not-yet-valid = 인증서 유효 기간이 아직 시작되지 않았습니다.
manage-cert-key = 개인 키를 분석할 수 없습니다.
manage-cert-key-encrypted = 먼저 개인 키에서 암호 문구를 제거하세요.
manage-cert-key-kind = 지원되지 않는 개인 키입니다. RSA 또는 ECDSA(P-256 또는 P-384)를 사용하세요.
manage-cert-mismatch = 개인 키가 인증서와 일치하지 않습니다.
manage-cert-uncovered = 새 인증서에 { $domains }이(가) 포함되지 않아 브라우저에 인증서 오류가 표시됩니다.
manage-cert-in-use = 다음 사이트에서 이 인증서를 사용 중입니다. 먼저 인증서를 변경하거나 HTTPS를 끄세요. { $sites }
manage-cert-incomplete = nginx 구성을 모두 읽을 수 없어 인증서 사용 여부를 확인할 수 없습니다.
manage-cert-delete-blocked = 인증서를 삭제할 수 없습니다.
manage-cert-too-large = 파일이 64 KiB를 초과해 인증서나 개인 키로 사용할 수 없습니다.
manage-site-proxy = 리버스 프록시
manage-site-static = 정적
manage-site-redirect-type = 리디렉션
manage-site-manual = 직접 작성
manage-site-enabled = 활성화됨
manage-site-disabled = 비활성화됨
manage-site-edited = 수정됨
manage-site-missing = 구성 삭제됨
manage-site-unloaded = 로드 안 됨
manage-site-applied = 적용됨.
manage-site-not-running = nginx가 중지되어 있습니다. 다음 시작 시 변경 사항이 적용됩니다.
manage-site-saved-invalid = 저장했지만 구성 검증은 여전히 실패합니다.
manage-site-restored = 마지막 변경이 중단되어 자동으로 되돌렸습니다.
manage-site-stopped = nginx가 중지되어 현재 사이트를 사용할 수 없습니다.
manage-site-selinux = SELinux가 nginx의 백엔드 연결을 차단합니다. 리버스 프록시는 502를 반환합니다.
manage-site-incomplete =
    { $line ->
       *[other] nginx 구성을 모두 읽지 못했습니다. { $file }, { $line }행 — { $reason }.
    }
manage-site-other-config = 이 호스트는 { $path }을(를) 사용합니다. Rokan은 systemd에서 /etc/nginx/nginx.conf로 실행되는 nginx만 관리합니다.
manage-site-no-binary = nginx 실행 파일을 찾을 수 없어 사이트는 읽기 전용입니다.
manage-site-unknown = nginx.service 상태를 확인할 수 없어 사이트는 읽기 전용입니다.
manage-site-create = 사이트 생성
manage-stats-settings-save = 사이트 통계 설정 저장
manage-site-save = 사이트 편집
manage-site-enable = 사이트 켜기
manage-site-disable = 사이트 끄기
manage-site-delete = 사이트 삭제
manage-site-version = 사이트 버전 복원
manage-site-overwrite = 구성 덮어쓰기
manage-site-detach = 직접 작성 사이트로 전환
manage-site-file-write = 구성 편집
manage-site-restore = 구성 복원 재시도
manage-cert-upload = 인증서 업로드
manage-cert-replace = 인증서 교체
manage-cert-delete = 인증서 삭제
manage-nginx-install = nginx 설치
manage-selinux-allow = nginx의 백엔드 서비스 연결 허용

agent-uninstall-sites =
    { $sites ->
       *[other] Rokan 사이트({ $sites }개)와 인증서({ $certs }개)는 호스트에 남아 계속 작동합니다. 다시 관리하려면 에이전트를 재설치하세요.
    }
agent-uninstall-retained = Rokan 사이트와 인증서는 호스트에 남아 계속 작동합니다. 다시 관리하려면 에이전트를 재설치하세요.
ui-sites = 사이트
ui-site-tab-sites = 사이트
ui-site-tab-stats = 통계
ui-stats-today = 오늘
ui-stats-yesterday = 어제
ui-stats-last7 = 최근 7일
ui-stats-last30 = 최근 30일
ui-stats-all-sites = 모든 사이트
ui-stats-pv = 페이지 조회 수
ui-stats-uv = 방문자
ui-stats-ips = IP
ui-stats-bytes = 트래픽
ui-stats-requests = 요청 수
ui-stats-error-rate = 오류율
ui-stats-paths = 인기 경로
ui-stats-referrers = 유입 경로
ui-stats-visitor-ips = 방문자 IP
ui-stats-countries = 지역
ui-stats-country-unknown = 알 수 없음
ui-stats-geo-credit = IP 위치 데이터 제공 DB-IP
ui-stats-geo-pending = IP 데이터베이스를 아직 다운로드하지 않아 지역이 ‘알 수 없음’으로 표시됩니다.
ui-stats-geo-failed = IP 데이터베이스 다운로드에 실패했습니다. 에이전트가 내일 다시 시도합니다.
ui-stats-clients = 클라이언트 및 크롤러
ui-stats-statuses = 상태 코드
ui-stats-errors = 오류 요청
ui-stats-slow = 느린 요청
ui-stats-direct = 직접 방문
ui-stats-other = 기타
ui-stats-settings = 통계 설정…
ui-stats-retention = 보관 일수
ui-stats-view = 통계 보기
ui-site-stats-toggle = 접속 통계
ui-site-stats-toggle-note = 끄면 이 사이트의 방문 추적이 중지됩니다. 기존 데이터는 만료될 때까지 유지됩니다.
ui-stats-empty = 선택한 기간에 방문이 없습니다.
ui-stats-disabled = 이 사이트의 접속 통계가 꺼져 있습니다.
ui-stats-manual = Rokan 외부에서 만든 사이트는 통계에서 제외됩니다.
ui-stats-dropped =
    { $count ->
       *[other] 너무 긴 접속 기록 { $count }개를 제외했습니다.
    }
ui-stats-unavailable = 통계를 사용할 수 없음
ui-stats-host = 호스트 시간
ui-stats-hourly = 시간별
ui-stats-daily = 일별
ui-stats-dates = { $from }~{ $to }
ui-stats-recent = 최근 요청 200개(사이트당 500개 보관)
ui-stats-retention-note = 1~365일로 입력하세요. 오래된 통계는 매일 삭제됩니다.
ui-stats-empty-note = 통계를 켠 시점부터 방문을 집계하며 에이전트가 매분 저장합니다.
ui-stats-disabled-note = 추적을 끄기 전에 수집한 데이터입니다.
ui-stats-manual-note = Rokan에서 만들고 관리하는 사이트만 추적합니다.
ui-stats-no-sites = 이 호스트에 Rokan 사이트 없음
ui-stats-no-sites-note = 새 사이트의 접속 통계는 기본적으로 켜져 있습니다.
ui-stats-client = 클라이언트
ui-stats-spider = 크롤러
ui-stats-share = 비율
ui-stats-count = 횟수
ui-stats-average = 평균
ui-stats-method = 메서드
ui-stats-no-rows = 기록 없음
ui-stats-duration =
    { $time ->
       *[other] { $time } ms
    }

ui-site-default = 기본 사이트(_)
ui-site-directory = 사이트 디렉터리 { $path }
ui-site-stopped = 실행 안 됨
ui-site-main = 기본 구성(nginx.conf) 편집…
ui-site-main-short = 기본 구성 편집…
ui-site-service = 서비스에서 nginx 보기
ui-site-type = 유형
ui-site-target = 대상 URL
ui-site-target-column = 대상
ui-site-listen = 수신
ui-site-config = 구성 파일
ui-site-log = 접속 로그
ui-site-log-unlisted = 호스트 목록에 이 접속 로그가 없습니다.
ui-site-modified = 마지막 수정
ui-site-line =
    { $line ->
       *[other] { $line }행
    }
ui-site-others = 이 파일의 다른 사이트
ui-site-manual-note = Rokan 외부에서 직접 작성한 사이트입니다. 구성을 텍스트로 편집하세요.
ui-site-forward = 프록시 전달
ui-site-forward-target = 전달 대상
ui-site-cert-path = 인증서 파일
ui-site-on = 켜짐
ui-site-off = 꺼짐
ui-site-disable = 끄기…
ui-site-enable = 활성화
manage-site-restore-files =
    { $count ->
       *[other] nginx 구성을 복원하지 못했습니다. 미복원 파일 { $count }개.
    }
ui-site-read-note = 목록이 불완전할 수 있습니다. 읽을 수 있는 구성에서만 도메인 충돌을 확인합니다.
ui-site-check-files = 파일을 확인하고 다시 시도하세요.
ui-site-applied = { $name } 변경 사항이 적용되었습니다. nginx를 다시 불러왔습니다.
ui-site-logs-help = 로그에서 nginx 오류 로그를 확인하세요.
ui-site-timeout = nginx 다시 불러오기 또는 포트 { $ports } 수신 대기 시간이 초과되어 변경을 되돌렸습니다.
ui-site-used = 이미 사용 중인 도메인
ui-site-busy = 이미 사용 중인 포트
ui-site-worker = 기본 구성에 user 지시문 없음
ui-site-preserved = 편집 내용이 보존되었습니다.
ui-site-view-history = 보기…
ui-site-version-create = 생성
ui-site-version-edit = 편집
ui-site-version-enable = 활성화
ui-site-version-disable = 비활성화
ui-site-version-restore = 복원
ui-site-version-overwrite = 덮어쓰기
ui-site-port-name =
    { $port ->
       *[other] { $name }(포트 { $port })
    }
ui-site-expires =
    { $days ->
       *[other] { $days }일 후
    }
ui-site-history = 버전 기록
ui-site-history-note = 최근 5개 버전을 유지합니다. 복원 시 해당 버전으로 구성을 다시 생성하고 접근 비밀번호는 유지합니다.
ui-site-current = 현재
ui-site-restore-this = 이 버전 복원…
ui-site-restore-title = { $time } 버전을 복원하시겠습니까?
ui-site-restore-detail = 구성을 다시 생성하고 nginx를 다시 불러옵니다. 현재 설정은 기록에 저장되고 접근 비밀번호는 유지됩니다.
ui-site-restore = 복원
ui-site-edit-config = 구성 편집
ui-site-impact =
    { $count ->
       *[other] 저장하면 이 파일의 사이트 { $count }개 모두에 영향을 줍니다. { $sites }.
    }
ui-site-file-restore = 현재 파일을 백업합니다. 복원 시 구성을 검증하고 nginx를 다시 불러옵니다.
ui-site-file-invalid = { $path } 편집 불가. 256 KiB 이하의 UTF-8 텍스트여야 합니다.
ui-site-conflict = 다른 곳에서 구성이 변경되었습니다. 로컬 초안은 그대로입니다. 다시 불러오면 로컬 변경 사항이 사라집니다.
ui-site-disable-title = 사이트 { $name }을(를) 끄시겠습니까?
ui-site-disable-detail = 구성 파일을 삭제하고 nginx를 다시 불러옵니다. 다시 켤 수 있도록 설정은 유지합니다. 해당 도메인의 요청에는 호스트의 기본 사이트가 응답합니다.
ui-site-delete-title = 사이트 { $name }을(를) 삭제하시겠습니까?
ui-site-delete-detail = 구성 파일, 설정 및 기록을 삭제하고 nginx를 다시 불러옵니다. 되돌릴 수 없습니다.
ui-site-delete-root = 사이트 디렉터리 { $path }도 삭제
ui-site-edited-title = { $name } 구성이 수동으로 편집되었습니다
ui-site-edited-detail = { $file } 파일이 Rokan에서 마지막으로 생성한 구성과 다릅니다. 양식 설정으로 덮어쓰거나 직접 작성으로 전환해 텍스트로 편집하세요.
ui-site-missing-title = { $name } 구성이 삭제되었습니다
ui-site-missing-detail = 사이트 설정은 남아 있습니다. 구성을 다시 생성하고 nginx를 다시 불러와 복원하세요.
ui-site-regenerate = 다시 생성
ui-site-save = 저장 후 적용
ui-site-save-note = 구성을 검증하고 nginx를 다시 불러옵니다. 실패하면 되돌립니다.
ui-site-name-hint = 구성 파일 rokan-{ $name }.conf. 생성 후에는 이름을 바꿀 수 없습니다.
ui-site-locked = 생성 후 변경 불가
ui-site-domains-hint = 한 줄에 하나씩 입력하세요. *.example.com 같은 와일드카드를 지원합니다.
ui-site-http = HTTP 포트
ui-site-http-hint = 비워 두면 HTTP 꺼짐
ui-site-https = HTTPS 켜기
ui-site-https-port = HTTPS 포트
ui-site-redirect-https = HTTP를 HTTPS로 리디렉션
ui-site-hsts = HSTS를 켜면 브라우저가 1년간 해당 도메인에 HTTPS를 사용합니다. 나중에 HSTS나 HTTPS를 꺼도 기존 방문자에게는 계속 적용됩니다.
ui-site-select-cert = 인증서 선택
ui-site-uncovered = 인증서에 해당 도메인이 포함되지 않음
ui-site-bind = 그래도 연결
ui-site-proxy-example = 예시로 { $source }을(를) { $target }에 전달합니다. 대상 경로가 일치하는 접두사를 대체합니다.
ui-site-remove-proxy =
    { $row ->
       *[other] 프록시 제거({ $row }행)
    }
ui-site-root = 사이트 디렉터리
ui-site-root-hint = 기본 디렉터리가 없으면 { $user } 소유로 임시 홈페이지와 함께 생성합니다. 다른 디렉터리는 미리 만들어야 합니다.
ui-site-index = 기본 페이지 파일
ui-site-index-hint = 파일 이름을 공백으로 구분
ui-site-method = 방식
ui-site-permanent = 영구(301)
ui-site-temporary = 임시(302)
ui-site-keep = 경로 및 쿼리 유지
ui-site-redirect-example = 예시로 { $source }에서 { $target }로 리디렉션합니다.
ui-site-rules = 리디렉션 규칙
ui-site-remove-rule =
    { $row ->
       *[other] 규칙 제거({ $row }행)
    }
ui-site-access = 접근 제어
ui-site-password = 접근 비밀번호
ui-site-add-user = 사용자 추가
ui-site-remove-user =
    { $row ->
       *[other] 사용자 제거({ $row }행)
    }
ui-site-password-note = 전체 사이트에 적용됩니다. 저장된 비밀번호는 볼 수 없습니다. 비워 두면 기존 비밀번호를 유지합니다.
ui-site-plain = HTTPS가 꺼져 있습니다. 접근 비밀번호가 평문으로 전송됩니다.
ui-site-unchanged = 변경 없음
ui-site-limit = 속도 제한
ui-site-rate = IP당 초당 요청 수
ui-site-burst = 버스트
ui-site-burst-note = 일시적으로 허용할 추가 요청 수
ui-site-custom = 사용자 지정 구성
ui-site-custom-note = server 블록 끝에 그대로 삽입합니다. 최대 16 KiB.
ui-site-absent = 이 호스트에 nginx가 설치되지 않음
ui-site-package = 공식 nginx.org 저장소를 추가하고 안정 버전 nginx를 설치한 뒤 자동 시작을 켭니다.
ui-site-no-package = 이 호스트에 apt, dnf, pacman이 없습니다. 직접 설치한 후 새로 고치세요.
ui-site-installing = nginx 설치 중…
ui-site-install-note = 페이지를 떠나거나 연결을 끊어도 호스트에서 설치가 계속됩니다.
ui-site-slow = 10분이 지나도 설치 중입니다…
ui-site-slow-note = 패키지 관리자가 다른 설치가 끝나기를 기다리고 있을 수 있습니다.
ui-site-installed = nginx가 설치되어 실행 중입니다.
ui-site-install-failed = nginx 설치 실패.
ui-site-start-failed = nginx를 설치했지만 시작하지 못했습니다.
ui-site-enable-failed = nginx를 설치했지만 자동 시작을 켜지 못했습니다.
ui-site-exit =
    { $code ->
       *[other] 종료 코드 { $code }
    }
ui-site-logs-note = 자세한 내용은 로그를 확인하세요.
ui-site-read-only = 사이트는 읽기 전용입니다.
ui-site-include = 사이트를 만들려면 기본 구성의 http 블록에 include /etc/nginx/conf.d/*.conf; 를 추가하세요.
ui-site-repair = 구성 편집에서 문제를 수정하고 다시 시도하세요.
ui-site-output = 출력 보기
ui-site-copy = 출력 복사
ui-site-stopped-note = 변경 사항은 저장되며 다음 시작 시 적용됩니다.
ui-site-not-reloaded = nginx를 다시 불러오지 않았습니다.
ui-site-closed = 방화벽이 포트 { $ports }을(를) 차단해 외부에서 { $name }에 접근할 수 없습니다.
ui-site-open = 허용
ui-site-allow = 허용
ui-site-selinux-note = 허용하면 httpd_can_network_connect가 켜집니다.
ui-site-not-included =
    { $count ->
       *[other] 기본 구성에 { $path }이(가) 더 이상 포함되지 않아 해당 Rokan 사이트 { $count }개가 로드되지 않았습니다.
    }
ui-cert-not-due-detail =
    { $days ->
       *[other] certbot은 만료 전 30일 이내에 갱신합니다. 이 인증서는 { $days }일 남았습니다.
    }
ui-cert-passed-detail = 인증 기관의 스테이징 환경에서 테스트했습니다. 인증서는 변경되지 않았으며 자동 갱신을 진행할 수 있습니다.
ui-cert-chain-order =
    { $next ->
       *[other] 인증서 { $next }은(는) 인증서 { $previous }의 발급자가 아닙니다.
    }
ui-cert-expired-on = 인증서가 { $date }에 만료되었습니다.
ui-cert-valid-from = 인증서는 { $date }부터 유효합니다.
ui-cert-uncovered = 새 인증서에서 누락된 도메인
ui-cert-uncovered-note = { $domains }. 이 인증서를 사용 중인 사이트는 { $sites }입니다. 브라우저에 인증서 오류가 표시됩니다.
ui-cert-replace-failed = 구성 검증에 실패했습니다. 기존 인증서를 계속 사용합니다.
ui-issue-done-days =
    { $days ->
       *[other] 인증서가 발급되었습니다. { $days }일 후 만료됩니다.
    }
ui-issue-cloud-saved = 호스트 연결 중 이 기기가 갱신합니다. 사이트 HTTPS 설정에서 인증서를 선택하세요.
ui-issue-config = 구성 검증 실패.
ui-issue-no-order = 검증 경로 확인에 실패했습니다. 주문이 생성되지 않아 한도에 반영되지 않습니다.
ui-issue-dns-timeout = 10분 동안 확인되지 않아 요청이 취소되었습니다. 추가한 레코드를 삭제해도 됩니다.
ui-issue-cloud = DNS · Cloudflare ({ $name })
ui-issue-early-note =
    { $days ->
       *[other] 인증서가 { $days }일 후 만료됩니다. 남은 기간이 유효 기간의 3분의 1 미만이면 자동 갱신이 시작됩니다. 잦은 요청은 인증 기관의 제한에 걸릴 수 있습니다.
    }
ui-issue-manual-early =
    { $days ->
       *[other] 인증서가 { $days }일 후 만료됩니다. 잦은 요청은 인증 기관의 제한에 걸릴 수 있습니다.
    }
ui-issue-renew-not-deployed = 새 인증서가 발급되었지만 배포되지 않았습니다 — { $reason }
ui-issue-renew-old = 사이트는 이전 인증서를 사용 중입니다.
ui-issue-site-failed = 사이트는 여전히 HTTP만 사용합니다.
ui-issue-site-edit = 사이트 편집…
ui-cert-chain = 인증서 체인(PEM)
ui-cert-chain-note = 사이트 인증서를 먼저 두고 그 뒤에 중간 인증서를 배치하세요.
ui-cert-private = 개인 키(PEM)
ui-cert-chain-hint = 인증서 체인 붙여넣기 또는 파일 선택
ui-cert-private-hint = 개인 키 붙여넣기 또는 파일 선택
ui-cert-private-note = 암호화되지 않은 RSA 또는 ECDSA(P-256, P-384). 개인 키는 이 호스트에만 저장되며 업로드 후 볼 수 없습니다.
ui-cert-replace-note =
    { $count ->
       *[other] 사용 중인 사이트는 { $count }개입니다. 검증 후 nginx를 다시 불러옵니다. 검증 실패 시 기존 인증서를 유지하는 사이트는 { $sites }입니다.
    }
ui-cert-replace-anyway = 그래도 교체
ui-cert-delete-title = 인증서 { $name }을(를) 삭제하시겠습니까?
ui-cert-delete-detail = 호스트에서 인증서와 개인 키가 영구 삭제됩니다.
ui-cert-trust = 신뢰
ui-cert-untrusted = 브라우저가 이 인증서를 신뢰하지 않을 수 있습니다
ui-cert-replaced =
    { $days ->
       *[other] 교체했습니다. 새 인증서는 { $days }일 후 만료됩니다.
    }
ui-cert-unused = 이 인증서를 사용하는 사이트가 없습니다.

manage-site-root-mounted = 사이트를 삭제했습니다. 마운트가 있거나 있을 수 있어 디렉터리는 유지했습니다.
manage-site-root-referenced = 사이트를 삭제했습니다. 다른 사이트에서 사용 중일 수 있어 디렉터리는 유지했습니다.
manage-site-command = 호스트에서 사이트 관리 명령을 실행하지 못했습니다.

ui-site-reread = 호스트에서 다시 불러오기
ui-cert-reused = 이미 저장된 인증서를 선택했습니다. 기존 연결은 변경되지 않았습니다.

monitor-agent-pending-sites = 에이전트를 교체하거나 제거하기 전에 보류 중인 사이트 변경을 복원하세요.
monitor-agent-missing-flock = 에이전트 교체 또는 제거에는 flock이 필요합니다. 먼저 util-linux를 설치하세요.

manage-issue-start = 인증서 신청
manage-issue-renew = 인증서 갱신
manage-issue-deploy = 인증서 배포 재시도
manage-issue-create = DNS 레코드 생성
manage-issue-remove = DNS 레코드 삭제
manage-issue-probe = HTTP 검증 파일에 접근할 수 없습니다. 사이트와 리디렉션을 확인하세요.
manage-issue-wildcard = 와일드카드 인증서는 DNS 검증이 필요합니다.
manage-issue-limit = 인증 기관의 요청 한도에 도달했습니다. 표시된 시간 이후에 다시 시도하세요.
manage-issue-auth = 인증 기관이 도메인 소유권을 확인하지 못했습니다.
manage-issue-dns-timeout = DNS 검증 시간 초과.
manage-issue-ca-unreachable = 인증 기관에 연결할 수 없습니다.
manage-issue-ca-response = 인증 기관의 응답이 잘못되었습니다.
manage-issue-timeout = 인증서 주문 시간 초과.
manage-issue-aborted = 인증서 요청이 취소되었습니다.
manage-issue-restarted = 발급 중 에이전트가 재시작되었습니다.
manage-issue-storage = 호스트에서 인증서 파일을 읽거나 저장할 수 없습니다.
manage-issue-deployment = 인증서 배포 실패.
manage-issue-reload = nginx가 인증서를 다시 불러오지 못했습니다. 배포를 다시 시도하세요.
manage-issue-bind = 인증서를 사이트에 연결하지 못했습니다.
manage-issue-token = 선택한 Cloudflare 토큰을 사용할 수 없습니다. 플랫폼 보안 비밀과 변수 이름을 확인하세요.
manage-issue-provider = Cloudflare가 TXT 레코드를 만들지 못했습니다. 영역 및 토큰 권한을 확인하세요.
manage-issue-mismatch = 에이전트의 DNS 레코드 이름이 요청 도메인과 일치하지 않아 요청을 중지했습니다.
manage-issue-save = 로컬 DNS 갱신 설정을 저장할 수 없습니다. 갱신 전에 인증서를 확인하세요.

ui-issue-apply = 신청
ui-issue-domains = 한 줄에 도메인 하나를 입력하세요. 와일드카드에는 DNS 검증이 필요합니다.
ui-issue-invalid = 서로 다른 도메인을 최대 100개 입력하세요. 국제화 도메인은 Punycode를 사용하세요.
ui-issue-validation = 검증 방식
ui-issue-http = 파일 검증
ui-issue-dns = DNS 검증
ui-issue-file-note = 사이트는 포트 80에서 검증 요청에 응답해야 합니다. 에이전트가 만료 전에 인증서를 갱신합니다.
ui-issue-cloud-note = 이 기기가 Cloudflare 레코드를 추가하고 연결 시 갱신합니다. 토큰은 이 기기에 보관됩니다.
ui-issue-manual-note = DNS 제공업체에 TXT 레코드를 추가하세요. 만료 전에 직접 갱신해야 합니다.
ui-issue-platform = DNS 제공업체
ui-issue-manual = 직접 레코드 추가
ui-issue-email = 연락 이메일(선택 사항)
ui-issue-email-note = 인증 기관에서 만료 및 계정 알림을 이 주소로 보낼 수 있습니다.
ui-issue-email-error = 올바른 이메일 주소를 입력하세요.
ui-issue-staging = 먼저 스테이징 환경에서 테스트
ui-issue-terms = 인증서를 신청하면 Let’s Encrypt 가입자 계약에 동의하는 것으로 간주됩니다.
ui-issue-probe = 검증 경로 확인
ui-issue-account = 계정 준비
ui-issue-order = 주문 생성
ui-issue-validate = 인증 기관의 도메인 검증 대기
ui-issue-finalize = 인증서 발급
ui-issue-download = 인증서 다운로드
ui-issue-deploy = nginx에 배포
ui-issue-waiting = DNS 레코드 대기 중
ui-issue-remaining =
    { $minutes ->
       *[other] { $minutes }분 { $seconds }초 남음. 시간이 지나면 요청이 실패합니다.
    }
ui-issue-records =
    { $count ->
       *[other] DNS 제공업체에 다음 TXT 레코드 { $count }개를 추가하세요. 같은 이름의 레코드는 모두 유지하세요.
    }
ui-issue-name-value = 이름 / 값
ui-issue-copy =
    { $index ->
       *[other] { $name }의 TXT 레코드 { $index } 값 복사
    }
ui-issue-cancel = 신청 취소
ui-issue-continue = 레코드 추가 완료, 계속
ui-issue-pending = 5분이 지났지만 일부 TXT 레코드가 없습니다. DNS 변경 전파에는 시간이 걸릴 수 있습니다.
ui-issue-force = 그래도 계속
ui-issue-wait = 계속 대기
ui-issue-checking = DNS 변경 전파 대기 중…
ui-issue-created =
    { $count ->
       *[other] Cloudflare로 TXT 레코드 { $count }개 추가
    }
ui-issue-done = 인증서가 발급되었습니다.
ui-issue-saved = 남은 기간이 유효 기간의 3분의 1 미만이면 에이전트가 자동 갱신합니다. 사이트 HTTPS 설정에서 인증서를 선택하세요.
ui-issue-cleanup = 다음 TXT 레코드는 더 이상 필요하지 않아 삭제해도 됩니다.
ui-issue-test-done = 스테이징 요청 성공.
ui-issue-test-note = 검증 및 발급에 성공했습니다. 브라우저는 스테이징 인증서를 신뢰하지 않습니다. 인증서는 저장하지 않았습니다.
ui-issue-production = 운영 환경에서 신청
ui-issue-undeployed = 인증서 발급 및 저장 완료, 배포 실패 — { $reason }
ui-issue-no-output = 이번 배포에 nginx 출력이 없습니다.
ui-issue-undeployed-note = 사이트에서 기존 인증서를 사용 중입니다. 다시 신청하지 말고 구성을 수정한 뒤 배포를 다시 시도하세요.
ui-issue-deploy-retry = 배포 재시도
ui-issue-retry = 다시 신청
ui-issue-probe-error = { $domain }의 검증 경로가 { $status }을(를) 반환했습니다.
ui-issue-probe-missing = 이 도메인의 사이트를 만들거나 기존 사이트에 추가하세요.
ui-issue-probe-note = 사이트가 포트 80에서 수신하고 /.well-known/acme-challenge/ 를 다른 곳으로 리디렉션하지 않는지 확인하세요.
ui-issue-auth-note = DNS, CDN 설정 및 방화벽의 포트 80 접근을 확인하세요. 로컬 검사로는 외부 접근을 확인할 수 없습니다.
ui-issue-limit = 인증 기관에서 이 도메인 요청을 제한했습니다. { $time } 이후에 다시 시도하세요.
ui-issue-origin = Rokan · 발급됨
ui-issue-auto = 켜짐 · 에이전트가 매일 확인
ui-issue-cloud-auto = 켜짐 · 호스트 연결 중 이 기기가 갱신
ui-issue-manual-auto = 꺼짐 · 수동 갱신 필요
ui-issue-manual-dns = DNS · 수동
ui-issue-last = 마지막 갱신
ui-issue-next = 다음 시도
ui-issue-ok = 성공
ui-issue-failed = 마지막 갱신 실패 — { $reason }
ui-issue-previous = 사이트가 현재 인증서를 계속 사용합니다.
ui-issue-early = 지금 { $name }을(를) 갱신하시겠습니까?
ui-issue-replace = 교체하면 자동 갱신이 꺼집니다
ui-issue-replace-note = { $name }은(는) Rokan에서 발급되었습니다. 교체하면 출처가 업로드로 바뀌고 자동 갱신이 중지됩니다.
ui-issue-replace-go = 교체 계속
ui-issue-port = 파일 검증에는 HTTP 포트 80이 필요합니다.
ui-issue-site-save = 저장 후 인증서 신청
ui-issue-site-note = 저장 후 파일 검증으로 신청
ui-issue-site-http = HTTP만 사용하여 사이트 저장
ui-issue-site-bind = 인증서 연결 및 HTTPS 켜기
ui-issue-site-conflict = 발급 중 사이트가 변경되었습니다. 인증서는 저장되었지만 자동 연결되지 않았습니다. 사이트 설정에서 선택하세요.
ui-issue-site-incomplete = 인증서 신청이 완료되지 않았습니다. 사이트는 HTTP만 사용합니다.
ui-issue-resume = 신청 재개
ui-issue-progress = 진행 상황 보기
ui-issue-remote = 다른 세션이 관리하는 요청입니다. 진행 상황만 볼 수 있습니다.
ui-issue-running = 진행 중
ui-issue-next-step = 시작 전
ui-issue-redirected = 이제 HTTP 요청이 HTTPS로 리디렉션됩니다.
ui-issue-manual-renew = 만료 전에 직접 갱신하세요. 갱신하려면 DNS 제공업체에 새 레코드를 추가해야 합니다.
ui-issue-probe-unreachable = 포트 80에 { $domain }에 해당하는 사이트가 없거나 검증 파일에 접근할 수 없습니다. 주문하지 않았습니다.
ui-issue-auth-dns = DNS 레코드 이름과 값을 확인하세요. 이름이 같은 TXT 레코드는 모두 유지하세요.
ui-issue-probed = 포트 80에서 { $domains }의 검증 파일에 접근할 수 있습니다.
ui-issue-http-ready = { $name }에서 포트 80으로 HTTP를 제공 중입니다.
ui-issue-next-note = 다음 자동 시도는 { $time }입니다.
ui-issue-copy-name =
    { $index ->
       *[other] TXT 레코드 { $index } 이름 복사
    }
manage-issue-download = 인증서는 발급되었지만 체인이 저장되지 않았습니다. 원래 주문에서 가져오세요.
ui-issue-fetch = 가져와서 배포
ui-issue-plain = 인증서를 연결할 때까지 접근 비밀번호는 HTTP로 평문 전송됩니다.
ui-issue-unsaved = DNS 갱신 설정을 로컬에 저장하지 못해 자동 갱신이 설정되지 않았습니다.
ui-issue-save-retry = 설정 저장 재시도
ui-issue-kept = 인증서를 저장했습니다. 사이트는 아직 HTTP만 사용합니다. 사이트 설정에서 인증서를 선택하세요.
ui-issue-cancel-bind = 자동 연결을 취소하지 못했습니다. 사이트의 HTTPS 상태를 확인하세요.

manage-security-install = fail2ban 설치
manage-security-ban = 주소 차단
manage-security-unban = 주소 차단 해제
manage-security-jail = 차단 규칙 변경
manage-security-allow = 허용 목록 업데이트
manage-ssh-settings = SSH 설정 업데이트
manage-ssh-restore = SSH 설정을 복원하지 못했습니다. 연결을 유지한 채 SSH 구성을 확인하세요.
manage-ssh-failed = SSH 설정을 적용하지 못했습니다.
manage-ssh-save-failed = SSH를 업데이트했지만 새 포트를 로컬에 저장하지 못했습니다. 기존 포트를 열어 두세요.
manage-ssh-overridden = 다른 구성 파일이 SSH 설정을 덮어써 변경 사항을 되돌렸습니다.
manage-ssh-password = 이 연결은 비밀번호 또는 키보드 대화형 인증을 사용합니다. 비밀번호 로그인을 끄기 전에 키로 연결하세요.
manage-ssh-pubkey = 공개 키로 연결 중입니다. 공개 키 로그인을 켜 두세요.
manage-ssh-root = root로 연결 중이므로 root 로그인을 끌 수 없습니다.
manage-ban-current = 현재 연결 주소는 차단할 수 없습니다.
manage-ban-allowed = 허용 목록에 있는 주소입니다.
manage-origin-unsupported = 이 호스트의 nginx는 realip 모듈 없이 빌드되어 방문자의 실제 주소를 확인할 수 없습니다.
manage-origin-range = 신뢰하는 프록시 범위 { $value }이(가) 잘못되었습니다.
manage-ban-positive = 시도 횟수, 관찰 기간 및 차단 시간은 모두 0보다 커야 합니다.
manage-ban-limit = 차단을 켜기 전에 속도 제한을 켜세요.
manage-ban-pending = 차단 규칙을 업데이트하지 못했습니다. 동기화를 다시 시도하세요.
manage-firewall-policy = 기본 정책 변경
manage-firewall-forward-add = 포트 포워딩 추가
manage-firewall-forward-delete = 포트 포워딩 제거
manage-firewall-ping = ping 정책 변경
manage-firewall-in = 인바운드
manage-firewall-out = 아웃바운드
manage-firewall-destination = 목적지 { $source }

ui-sec-title = 보안
ui-sec-ssh = 적용된 설정(sshd -T)
ui-sec-logs = 로그인 기록 보기
ui-sec-edit = 편집…
ui-sec-password = 비밀번호 로그인
ui-sec-key = 공개 키 로그인
ui-sec-root = root 로그인
ui-sec-keys = 키만
ui-sec-deny = 금지
ui-sec-socket = 이 호스트에서는 ssh.socket이 연결을 수신합니다.
ui-sec-socket-detail = 포트를 변경하면 ssh.socket과 ssh.service를 업데이트하고 재시작합니다. 기존 연결은 유지됩니다.
ui-sec-matches = sshd_config의 Match 블록이 일부 계정 또는 출발지에 대해 이 기본값을 재정의합니다.
ui-sec-no-ssh = SSH 설정을 사용할 수 없습니다.
ui-sec-kbd = 키보드 대화형 로그인에도 적용
ui-sec-kbd-method = 키보드 대화형
ui-sec-port-note = 포트는 쉼표로 구분하세요. 새 포트를 검증하고 기존 포트를 닫을 때까지 두 포트 모두 열려 있습니다.
ui-sec-port-error = 1~65535 범위의 포트를 입력하세요. 현재 포트를 유지하거나 새 포트를 추가하세요.
ui-sec-apply = 적용
ui-sec-done = SSH 설정이 적용되었습니다.
ui-sec-keep = 지금은 두 포트를 모두 열어 두세요.
ui-sec-switch =
    { $port ->
       *[other] 포트 { $port }을(를) 검증하고 저장했습니다. 기존 포트를 닫기 전에 다시 연결하세요.
    }
ui-sec-ready =
    { $port ->
       *[other] 포트 { $port }에 연결되었습니다.
    }
ui-sec-old =
    { $port ->
       *[other] 포트 { $port }은(는) 아직 수신 중입니다.
    }
ui-sec-close-old =
    { $port ->
       *[other] 기존 포트 { $port } 닫기
    }
ui-sec-remove-rule =
    { $port ->
       *[other] 포트 { $port } 허용 방화벽 규칙도 삭제
    }
ui-sec-later = 나중에
ui-sec-failed =
    { $port ->
       *[other] 포트 { $port } 연결에 실패해 변경을 되돌렸습니다.
    }
ui-sec-check =
    { $port ->
       *[other] sshd는 여전히 포트 { $old }에서 수신 중입니다. 클라우드 보안 그룹이나 상위 방화벽이 포트 { $port }을(를) 허용하는지 확인하세요.
    }
ui-sec-overridden = 이 파일은 Rokan 설정보다 먼저 읽힙니다. sshd는 처음 읽은 값을 사용합니다.
ui-sec-time =
    { $n ->
       *[other] { $n }초 남음
    }
ui-sec-missing = 이 호스트에 fail2ban이 설치되지 않음
ui-sec-install-note = fail2ban은 로그인 실패 등의 로그를 바탕으로 출발지 주소를 자동 차단합니다. 기본적으로 10분 내 SSH 로그인 5회 실패 시 1시간 차단합니다.
ui-sec-epel-note = 이 시스템은 EPEL로 fail2ban을 제공합니다. 먼저 epel-release를 설치해 EPEL을 켭니다.
ui-sec-rhel = 이 시스템은 EPEL로 fail2ban을 제공합니다. Red Hat 안내에 따라 EPEL을 켠 뒤 새로 고치세요.
ui-sec-epel = EPEL 활성화 후 설치…
ui-sec-confirm-epel = EPEL을 켜고 fail2ban을 설치하시겠습니까?
ui-sec-repo = epel-release를 설치해 Fedora가 관리하는 EPEL 저장소를 추가한 후 fail2ban을 설치합니다.
ui-sec-enable = 활성화 후 설치
ui-sec-old-version = 규칙 및 차단을 관리하려면 0.11 이상으로 업그레이드하세요.
ui-sec-installing = fail2ban 설치 중…
ui-sec-installed = fail2ban을 설치하고 시작했습니다.
ui-sec-install-failed = fail2ban을 설치하지 못했습니다.
ui-sec-start-failed = fail2ban을 설치했지만 시작하지 못했습니다.
ui-sec-enable-failed = fail2ban을 설치했지만 자동 시작을 켜지 못했습니다.
ui-sec-running = 실행 중
ui-sec-stopped = 중지됨
ui-sec-count =
    { $n ->
       *[other] 차단된 주소 { $n }개
    }
ui-sec-rules = 규칙
ui-sec-name = 이름
ui-sec-attempts = 시도 횟수
ui-sec-window = 관찰 기간
ui-sec-duration = 차단 시간
ui-sec-active = 현재 차단
ui-sec-enabled = 활성화
ui-sec-repeat = 반복 위반
ui-sec-manual = 수동 차단
ui-sec-other = 기타
ui-sec-site = 사이트 { $name }
ui-sec-rule-edit = 규칙 편집
ui-sec-rule-note = 관찰 기간 내에 임계값에 도달하면 출발지 주소를 차단합니다.
ui-sec-bans = 차단 목록
ui-sec-search = 주소 검색
ui-sec-address = 주소
ui-sec-at = 차단 시각
ui-sec-left = 남은 시간
ui-sec-permanent = 영구
ui-sec-nginx = 사이트 내(403)
ui-sec-unban = 차단 해제
ui-sec-ban = 차단
ui-sec-add-ban = 수동 차단…
ui-sec-ban-hint = 무기한 차단하려면 방화벽에 거부 규칙을 추가하세요.
ui-sec-partial =
    { $n ->
       *[other] 목록이 잘렸습니다. 총 { $n }개 항목입니다.
    }
ui-sec-allow = 허용 목록
ui-sec-all = 모든 규칙에 적용
ui-sec-add = 추가…
ui-sec-range = 주소 또는 네트워크
ui-sec-added = 현재 주소 { $address }을(를) 허용 목록에 추가했습니다.
ui-sec-nat = 이 주소의 로그인 실패는 차단을 유발하지 않습니다. NAT나 공유 게이트웨이를 통해 다른 사람도 같은 주소를 쓸 수 있습니다.
ui-sec-undo = 실행 취소
ui-sec-remove = 허용 목록에서 { $address }을(를) 제거하시겠습니까?
ui-sec-remove-note = 현재 연결에서 사용하는 주소입니다. 삭제 후 로그인이 반복해서 실패하면 차단될 수 있습니다.
ui-sec-note = 차단은 주소 집합을 사용하며 방화벽 규칙에 표시되지 않습니다.
ui-sec-logins = SSH 로그인 · 최근 7일
ui-sec-journal = 호스트 로그에서 읽으며 저장하지 않음
ui-sec-truncated =
    { $n ->
       *[other] 최근 { $n }개 기록만 집계했습니다. 이전 기록은 읽지 않았습니다.
    }
ui-sec-loading = SSH 로그인 기록 읽는 중…
ui-sec-empty = 최근 7일 동안 SSH 로그인이 없습니다. 호스트의 로그 보관 기간이 더 짧을 수 있습니다.
ui-sec-ok =
    { $n ->
       *[other] 성공 { $n }회
    }
ui-sec-fail =
    { $n ->
       *[other] 실패 { $n }회
    }
ui-sec-attackers = 실패 횟수가 많은 출발지
ui-sec-last =
    { $n ->
       *[other] 실패 { $n }회 · 마지막 { $time }
    }
ui-sec-banned = 차단 중
ui-sec-recent = 최근 로그인 성공
ui-sec-in = 수신
ui-sec-out = 송신
ui-sec-direction = 방향
ui-sec-target = 목적지
ui-sec-unsupported = 이 버전의 firewalld는 아웃바운드 규칙을 지원하지 않습니다.
ui-sec-forward = 포트 포워딩
ui-sec-add-forward = 포워딩 추가
ui-sec-external = 외부 포트
ui-sec-dest = 목적지 주소
ui-sec-port = 대상 포트
ui-sec-local = 로컬
ui-sec-loopback = 로컬로 전달하려면 목적지를 비워 두세요.
ui-sec-docker = 호스트에서 Docker가 실행 중입니다. 주소 변환 규칙이 이 규칙과 충돌할 수 있습니다.
ui-sec-masq = 다른 호스트로 전달할 때 반환 트래픽은 이 호스트에서 주소 변환을 사용합니다.
ui-sec-policy = 기본 정책
manage-firewall-default = 기본값
ui-sec-zone = 기본 영역 { $zone }의 대상
ui-sec-reload = firewalld를 다시 불러오면 실행 중에만 적용된 규칙이 사라집니다.
ui-sec-dns = 아웃바운드를 거부하면 DNS, 패키지 저장소 및 필요한 서비스에 아웃바운드 허용 규칙을 추가하세요.
ui-sec-ping = ping 차단
ui-sec-unping = ping 허용
ui-sec-ping-note = 이 호스트는 ICMP 에코 요청에 응답하지 않게 됩니다. 일부 모니터링 도구는 ping으로 가용성을 확인합니다.
ui-sec-inversion = 먼저 이 영역에서 ICMP 차단 반전을 끄세요.
ui-sec-service = 서비스에서 { $name } 보기
ui-sec-origin = 출처
ui-sec-proxy = CDN 또는 프록시 뒤의 사이트
ui-sec-real = 로그, 속도 제한 및 차단에 방문자의 실제 주소를 사용합니다.
ui-sec-provider = 프록시
ui-sec-custom = 사용자 지정
ui-sec-cloud = Cloudflare 주소 범위는 Rokan과 함께 업데이트됩니다.
ui-sec-ranges = 프록시 주소
ui-sec-ranges-note = 한 줄에 주소 또는 네트워크 하나를 입력하세요. 이 프록시의 요청에만 X-Forwarded-For를 사용합니다.
ui-sec-limit = 속도 제한 반복 위반 차단
ui-sec-need = 먼저 보안에서 fail2ban을 설치하세요.
ui-sec-web = 방화벽에서 포트 80 및 443의 출발지를 차단합니다.
ui-sec-web-proxy = nginx는 차단된 방문자에게 403을 반환합니다.
ui-sec-not-running = 먼저 서비스에서 fail2ban을 시작하세요.
ui-sec-ssh-changes = 다른 계정과 로그인 방식에 영향을 줄 수 있습니다.
ui-sec-firewall-target = 출발지 / 목적지
ui-sec-close-error = 새 포트는 열려 있습니다. 다시 시도하기 전에 SSH 설정을 확인하세요.
manage-fw-save-runtime = 실행 중인 규칙과 영구 규칙이 다릅니다. 실행 중인 규칙을 영구 구성에 저장한 뒤 다시 시도하세요.
manage-fw-policy-lockout =
    { $port ->
       *[other] 이 인바운드 정책은 포트 { $port }의 새 SSH 연결을 차단할 수 있습니다. 검증 실패 시 60초 안에 복원됩니다.
    }
manage-security-restore = fail2ban을 복원하지 못했습니다. 구성 및 활성 jail을 확인하세요.
manage-security-failed = fail2ban 작업 실패.
manage-security-conflict = 보안 설정이 변경되었습니다. 페이지를 새로 고치세요.
manage-ban-rejected = 사이트는 저장되었지만 fail2ban 구성 검증에 실패해 차단 규칙이 업데이트되지 않았습니다.
ui-sec-block-ping = ping을 차단하시겠습니까?
ui-sec-ban-duration = 기간
ui-sec-zone-accept = 허용
ui-sec-zone-reject = 거부
ui-sec-direct = 직접 연결
ui-sec-output = 세부 정보 보기
ui-sec-mail = 발신 메일 차단
manage-override-password = 설정을 복원했습니다. 다른 구성이 비밀번호 로그인을 재정의합니다.
manage-override-key = 설정을 복원했습니다. 다른 구성이 공개 키 로그인을 재정의합니다.
manage-override-root = 설정을 복원했습니다. 다른 구성이 root 로그인을 재정의합니다.
manage-override-port = 설정을 복원했습니다. 다른 구성이 수신 포트를 재정의합니다.
ui-sec-limit-summary =
    { $rate ->
       *[other] 초당 { $rate }, 버스트 { $burst }
    }
ui-sec-ban-summary =
    { $count ->
       *[other] { $seconds }초 동안 { $count }회 시 { $duration } 차단
    }
manage-ban-restore = 차단 규칙 동기화와 기존 fail2ban 구성 복원에 실패했습니다. 구성 및 활성 jail을 확인하세요.

manage-install-failed-stale = 필요한 패키지를 찾을 수 없습니다. 저장소 색인이 오래되었을 수 있습니다.
manage-install-failed-locked = 다른 패키지 관리자가 실행 중입니다. 나중에 다시 시도하세요.
manage-install-failed-signature = 패키지 서명 검증에 실패했습니다. 호스트의 저장소 구성을 확인하세요.
manage-install-failed-untrusted-key = nginx.org 서명 키가 Rokan에 내장된 어떤 지문과도 일치하지 않습니다. 저장소 파일을 쓰지 않고 설치를 중지했습니다.
manage-install-failed-other = 설치 실패. 자세한 내용은 출력을 확인하세요.
manage-install-note-repo-unsupported = nginx.org가 이 OS 버전을 지원하지 않아 시스템 저장소로 전환했습니다.
manage-install-note-repo-unreachable = nginx.org에 연결할 수 없어 시스템 저장소로 전환했습니다.
manage-install-note-include = nginx.conf에서 Rokan 사이트 디렉터리를 켰습니다. 원본 파일을 { $path }에 백업했습니다.
manage-include-done = Rokan 사이트 디렉터리를 켰습니다. 원본 파일을 { $path }에 백업했습니다.
manage-include = Rokan 사이트 디렉터리 활성화
manage-package-install = 패키지 설치
manage-package-update = 패키지 업데이트
manage-package-check = 업데이트 확인
ui-package-upgrade-and-install = 시스템 업그레이드 후 설치…
ui-upgrade-confirm-title = 전체 시스템을 업그레이드하시겠습니까?
ui-upgrade-confirm-body = pacman -Syu는 호스트의 모든 패키지를 업그레이드하며 커널도 포함될 수 있습니다. 재시작이 필요할 수 있습니다. 되돌릴 수 없습니다.
ui-upgrade-confirm-action = 업그레이드 후 설치
ui-upgrade-confirm-update = 시스템 업그레이드
ui-include-confirm-title = Rokan 사이트 디렉터리 활성화
ui-include-confirm-body = { $path }의 http 블록 끝에 다음 줄을 추가해야 합니다. 먼저 원본을 백업합니다. nginx -t가 성공할 때만 적용하고 실패하면 자동 복원합니다.
ui-include-confirm-action = nginx.conf 수정
ui-include-manual = Rokan에서 nginx 구성을 자동 변경할 수 없습니다({ $reason }). 다음 줄을 http 블록에 직접 추가한 뒤 새로 고치세요.
ui-include-no-http = http 블록이 nginx.conf 외부에 있음
ui-include-other-main = 기본 구성 파일이 /etc/nginx/nginx.conf가 아님
ui-firewall-absent = 이 호스트에 ufw와 firewalld가 모두 설치되지 않음
ui-firewall-install = { $name } 설치
ui-firewall-installed-inactive = 설치되었지만 꺼져 있습니다.
ui-package-source-official = 출처 nginx.org
ui-package-source-system = 출처 시스템 저장소
ui-package-official-note = nginx.org 저장소는 자동 보안 업데이트 대상이 아닙니다. 정기적으로 업데이트를 확인하세요.
ui-package-check = 업데이트 확인
ui-package-checking = 확인 중…
ui-package-latest = 최신 버전입니다
ui-package-available = 업데이트 가능 { $version }
ui-package-update = 업데이트
ui-package-upgrade-system = 시스템 업그레이드…
ui-package-checked-at = 마지막 확인 { $time }
ui-site-package-arch = pacman으로 공식 Arch 저장소에서 nginx를 설치하고 자동 시작을 켭니다. 다른 소프트웨어는 업그레이드하지 않습니다.
ui-fw-cloud-note = 클라우드 보안 그룹이 여전히 접근을 제한할 수 있습니다.
ui-fw-install-note =
    { $port ->
       *[other] 방화벽을 켤 때 먼저 현재 SSH 포트 { $port }을(를) 허용한 후 새 연결을 검증합니다.
    }
ui-fw-installing = { $name } 설치 중…
ui-package-install-error = 설치 실패 — { $reason }
ui-package-check-error = 업데이트를 확인하지 못했습니다.
ui-package-update-error = 업데이트 실패.
ui-package-stale-note = pacman은 호스트의 현재 패키지 목록을 사용합니다. 설치 전에 전체 시스템을 업그레이드할 수 있습니다.
ui-package-signature = 패키지 서명 검증 실패.
ui-package-keyring = 호스트 터미널에서 이 명령으로 키링을 업데이트하고 다시 시도하세요.
ui-package-untrusted-note = 나중에 다시 시도하거나 호스트에서 nginx.org까지의 네트워크 경로에 변조가 없는지 확인하세요.
ui-package-upgrading = 시스템 업그레이드 및 { $name } 설치 중…
ui-package-upgrade-running = 시스템 업그레이드 중…
ui-package-upgrade-note = 페이지를 떠나거나 연결을 끊어도 호스트에서 업그레이드가 계속됩니다.
ui-package-upgraded = 시스템을 업그레이드했습니다.
ui-package-upgraded-installed = 시스템을 업그레이드하고 { $name }을(를) 설치해 시작했습니다.
ui-package-reboot = 커널이 업그레이드되었다면 새 커널을 사용하려면 호스트를 재시작하세요.
ui-package-updating = { $name } 업데이트 중…
ui-package-updated = { $name } 업데이트 완료.
ui-package-nginx-restart = 새 버전이 nginx -t를 통과하면 nginx가 재시작됩니다.
ui-package-fail2ban-restart = 업데이트 후 fail2ban이 재시작됩니다. 기존 차단은 유지됩니다.
ui-package-nginx-invalid = nginx를 { $version } 버전으로 업데이트했지만 구성이 nginx -t를 통과하지 못해 재시작하지 않았습니다.
ui-package-nginx-old = 이전 버전이 계속 요청을 처리합니다. 구성을 수정하고 서비스에서 nginx를 재시작하세요.
ui-include-needed = 기본 구성에 Rokan 사이트 디렉터리가 없습니다.
ui-include-reverted = 새 구성이 nginx -t를 통과하지 못해 기존 nginx.conf를 복원했습니다.
activity-management-interrupted = { $name } · { $action } · { $target } · 중단되었습니다. 결과를 알 수 없습니다.
activity-management-started = { $name } · { $action } · { $target } · 시작
manage-package-upgrade = 시스템 업그레이드
manage-package-upgrade-install = 시스템 업그레이드 후 설치
manage-install-failed-upgrade-required = 보류 중인 시스템 업그레이드가 있습니다. 개별 패키지 설치 시 부분 업그레이드가 될 수 있습니다. 먼저 시스템을 업그레이드하세요.
manage-check-failed-other = 업데이트를 확인하지 못했습니다. 자세한 내용은 출력을 확인하세요.
manage-update-failed-other = 업데이트 실패. 자세한 내용은 출력을 확인하세요.
ui-sync-open = 동시 입력
ui-sync-title =
    { $n ->
       *[other] 세션 { $n }개에 입력을 동기화하시겠습니까?
    }
ui-sync-local = 로컬 세션
ui-sync-remote = 원격 세션
ui-sync-start = 동기화 시작
ui-sync-active =
    { $n ->
       *[other] 입력 동기화 · 세션 { $n }개
    }
ui-sync-edit = 대상 변경…
ui-sync-stop = 동기화 중지
ui-sync-stale = 세션이 변경되었습니다. 대상을 확인하고 다시 시도하세요.
ui-quick-name = 이름
ui-quick-click = 클릭 시
ui-quick-fill = 삽입
ui-quick-direct = 즉시 실행
ui-quick-group-help = 그룹을 선택하거나 새 이름을 입력하세요.
ui-panel-commands = 명령
ui-quick-filter = 명령 필터링
ui-quick-target = { $name }에 전송
ui-quick-empty = 빠른 명령 없음
ui-quick-empty-note = 자주 쓰는 명령을 저장해 클릭 한 번으로 삽입하거나 실행하세요.
ui-quick-create = 빠른 명령 추가…
ui-quick-no-results = 일치하는 명령 없음
ui-quick-multiline = 줄 바꿈이나 제어 문자가 있는 명령은 명령 모음에만 넣을 수 있습니다.
ui-keep-off-short = 세션 유지: 끔
ui-shot-troubleshoot = 문제 진단
ui-monitor-interface-count =
    { $n ->
       *[other] 인터페이스 { $n }개
    }
ui-search-reveal = 파일 패널에서 보기
ui-search-disk =
    { $percent ->
       *[other] 디스크 사용률 { $percent }
    }
ui-search-memory =
    { $percent ->
       *[other] 메모리 사용률 { $percent }
    }
ui-log-export-failed = 진단 로그를 내보내지 못했습니다
ui-empty-configs =
    { $n ->
       *[other] 발견한 구성 { $n }개
    }
ui-welcome-configs =
    { $n ->
       *[other] 구성 { $n }개
    }
hosts-column-kernel = 커널 버전
ui-host-load = 1 / 5 / 15분 부하 { $values }
ui-running-for = 가동 시간 { $time }
ui-monitor-partial = 다른 지표는 계속 갱신됩니다. SSH 연결은 활성 상태입니다.
ui-monitor-updated =
    { $seconds ->
       *[other] { $seconds }초 전 업데이트
    }
ui-monitor-stopped =
    { $seconds ->
       *[other] { $seconds }초 전 업데이트 중지
    }
ui-monitor-fetching = 모니터링 데이터 가져오는 중
ui-monitor-error-row = 데이터 사용 불가 · { $reason }
ui-transfers-total-progress =
    { $percent ->
       *[other] 전체 진행률 { $percent }
    }
activity-detail-key = SSH 키 { $key }
activity-detail-alert = 경고
activity-disk-usage =
    { $percent ->
       *[other] { $name } · { $path } 사용률 { $percent }
    }
ui-tray-quit = Rokan 종료
ui-tray-lock-disabled = 먼저 설정에서 잠금 비밀번호를 설정하세요.
ui-tray-today =
    { $n ->
       *[other] 오늘 호출 { $n }회
    }
ui-lock-notifications =
    { $n ->
       *[other] 알림 { $n }개
    }
ui-auto-collapse-hint = 공간이 부족하면 세부 정보, 사이드바 순으로 접기
ui-pin-metrics-hint = 드래그하여 정렬 · 지표 1~3개 선택
ui-pin-preview = 미리보기
ui-pin-preview-hint = 아래 설정을 변경하면 바로 반영됩니다
ui-pin-example = 예시
ui-pin-zoom = 3배 확대
ui-pin-minimum = 하나 이상 표시
ui-pin-position = { $name }, { $n }번째 항목
ui-pin-left-right = 왼쪽에서 오른쪽으로
ui-pin-outer-inner = 바깥쪽에서 안쪽으로
ui-settings-font-size = 글자 크기
ui-scrollback-hint = 1,000~100,000, 1,000 단위
    .windows = 1,000~100,000 · 1,000 단위
ui-osc52-write-hint = 호스트 프로그램(tmux, vim)이 이 Mac의 클립보드에 쓸 수 있도록 허용합니다.
    .windows = 호스트 프로그램(tmux, vim)이 이 PC의 클립보드에 쓸 수 있도록 허용합니다.
    .linux = 호스트 프로그램(tmux, vim)이 이 컴퓨터의 클립보드에 쓸 수 있도록 허용합니다.
ui-shortcut-window = 윈도우 및 패널
ui-shortcut-zoom = 확대/축소
ui-shortcut-panes = 탭 및 창
ui-shortcut-focused = 터미널에 초점이 있을 때
ui-shortcut-default = 기본값 { $key }
ui-about-software = 소프트웨어 업데이트
ui-about-credits = 라이선스 및 감사의 말
ui-about-license = 라이선스
ui-about-license-hint = Rokan은 GPL-3.0에 따라 배포됩니다
ui-about-view-license = 라이선스 보기
ui-about-components = 오픈 소스 구성 요소
ui-about-components-missing = 이 버전의 오픈 소스 구성 요소 목록은 아직 게시되지 않았습니다
ui-about-view-all = 모두 보기
ui-key-state-deployed = 호스트에 추가됨
ui-key-related = 관련 호스트
ui-key-source = 원본
ui-key-private = 개인 키
keys-source-generated = Rokan에서 생성
keys-source-imported = 파일에서 가져옴
keys-source-unknown = 알 수 없는 출처
keys-encrypted = 암호화됨
ui-known-host-type = 키 유형
ui-copy-fingerprint = 지문 복사
ui-security-set-warning = 이전 키체인 백업에는 비밀번호 보호가 없는 마스터 키가 남아 있습니다. 비밀번호를 잊으면 복구 키 없이는 저장된 로그인 정보를 복구할 수 없습니다.
    .windows = 이전 Windows 자격 증명 백업에는 비밀번호 보호가 없는 마스터 키가 남아 있습니다. 비밀번호를 잊으면 복구 키 없이는 저장된 로그인 정보를 복구할 수 없습니다.
    .linux = 이전 키링 백업에는 비밀번호 보호가 없는 마스터 키가 남아 있습니다. 비밀번호를 잊으면 복구 키 없이는 저장된 로그인 정보를 복구할 수 없습니다.
ui-backup-restore-question = 백업에서 복원하시겠습니까?
ui-editor-test-via = { $jump } 경유
ui-import-commit = 선택한 호스트 가져오기
import-status-create = 가져올 예정
import-status-existing = 이미 있어 건너뜀
import-status-overwrite = 이미 있어 덮어씀
import-status-skip = 건너뛸 예정
import-status-user = 가져올 예정입니다. 연결할 때 사용자 이름을 입력하세요.
import-status-key = 가져올 예정입니다. 개인 키가 없으므로 연결할 때 키를 선택하세요.
import-status-match = 지원되지 않는 Match 조건
ui-prompt-hostkey-note = “{ $name }”에 처음 연결합니다. 저장된 지문이 없습니다. 신뢰하기 전에 서버 관리자에게 지문을 확인하세요.
ui-prompt-hostkey-save = 호스트를 신뢰하면 지문이 저장됩니다
ui-hostkey-changed-title = 호스트 지문 변경됨
ui-hostkey-changed-note = “{ $name }” 지문이 저장된 기록과 다릅니다. 호스트 키가 교체되었거나 누군가 호스트를 사칭할 수 있습니다. 서버 관리자에게 새 지문을 확인하세요.
ui-hostkey-saved = 저장일 { $date }
ui-login-no-password = 이 호스트에 저장된 비밀번호가 없습니다.
login-rejected = 호스트가 시도한 로그인 방식을 거부했습니다
login-incomplete = 인증이 완료되지 않았습니다
ui-host-login-reason = 로그인 실패 · { $reason }
ui-host-authenticating = 인증 중
ui-session-lost = 연결 끊김
ui-session-keeping = 세션 유지 활성화됨
ui-session-retry = 다시 연결
ui-session-retry-now = 지금 다시 연결
ui-session-retry-failed = 재연결 실패
ui-session-retry-note = { $reason }. 터미널 출력은 보존되며 일시적으로 입력할 수 없습니다.
ui-import-wildcards = 와일드카드 구성은 개별 호스트로 가져올 수 없습니다
ui-transfers-filter = 전송 필터링
ui-transfers-status = 상태
ui-transfers-connection = 연결
ui-transfers-reuse = 공유 SSH 연결
ui-transfers-progress = 진행률
ui-transfers-transferred = 전송됨
ui-transfers-resolve = 충돌 해결…
ui-transfers-replace = 파일 교체
ui-transfers-conflict-download = 다운로드할 파일
ui-transfers-conflict-upload-note = 원격 폴더 { $path }에 같은 이름의 파일이 있습니다. 업로드한 파일로 교체하면 되돌릴 수 없습니다.
ui-transfers-conflict-download-note = 로컬 폴더 { $path }에 같은 이름의 파일이 있습니다. 다운로드한 파일로 교체하면 되돌릴 수 없습니다.
ui-forwards-filter = 포트 포워딩 필터링
ui-forwards-all = 모든 포트 포워딩
ui-forwards-start-all = 모두 시작
ui-forwards-stop-all-idle = 이 포트를 통한 연결이 끊깁니다.
ui-forwards-quoted = “{ $name }”
ui-forwards-disconnected = 호스트 연결 끊김
ui-forward-disconnect = 연결 해제 시
ui-forward-types = 포트 포워딩 유형
ui-forward-occupied = “{ $name }”에서 사용 중
ui-forward-occupied-port =
    { $port ->
       *[other] 로컬 포트 { $port } 사용 중입니다. 다른 포트를 선택해 저장하세요.
    }
containers-stop-ports =
    { $extra ->
       *[other] 컨테이너의 서비스가 중지되고 포트 { $extra }을(를) 통한 기존 연결이 끊깁니다.
    }
containers-stop-button = 컨테이너 중지
containers-down-networks = { " " }삭제할 프로젝트 네트워크에 { $names }이(가) 포함됩니다.
containers-down-volumes = { " " }유지할 명명된 볼륨에 { $names }이(가) 포함됩니다.
containers-image-in-use = { $names }에서 사용 중입니다. 먼저 컨테이너를 삭제하세요.
containers-network-in-use =
    { $n ->
       *[other] 연결된 컨테이너 { $n }개. 네트워크를 삭제하기 전에 연결을 끊거나 삭제하세요.
    }
ui-container-project = Compose 프로젝트
ui-container-cleanup = 정리
ui-container-no-users = 없음
ui-container-volume-count =
    { $n ->
       *[other] 볼륨 { $n } · 사용 중 { $used }
    }
ui-container-volume-hint = “—”는 드라이버가 크기를 제공하지 않음을 뜻합니다
ui-container-offline = { $host } 연결 끊김
ui-container-last = 마지막 연결 { $when }. 컨테이너를 보려면 연결하세요.
ui-container-connect = 컨테이너를 보려면 연결하세요.
ui-container-image-hint = 저장소와 태그를 입력하세요. 기본 태그는 latest입니다.
ui-container-layers-progress =
    { $n ->
       *[other] 레이어 { $n } · 완료 { $done }
    }
ui-container-layer-exists = 이미 있음
ui-container-layer-done = 완료
ui-container-layer-download = 다운로드 중
ui-container-layer-wait = 대기 중
ui-container-layer-extract = 압축 해제 중
ui-container-layer-verify = 검증 중
ui-container-layer-downloaded = 다운로드됨
ui-container-pull-failed = 가져오기 실패. 저장소와 태그를 확인하세요. 비공개 저장소인 경우 먼저 호스트에서 docker login을 실행하세요.
ui-container-pull-tag = 태그 { $tag }을(를) 찾을 수 없습니다. 태그를 확인하고 비공개 저장소라면 호스트에서 docker login을 실행하세요.

error-cloud-locked = Rokan이 잠겨 있습니다. 먼저 잠금을 해제하세요.
error-cloud-unauthorized = 로그인이 더 이상 유효하지 않습니다. 다시 로그인하세요.
error-cloud-too-large = 백업이 64 MiB 제한을 초과했습니다.
error-cloud-rate-limited = 요청이 너무 많습니다. 나중에 다시 시도하세요.
error-cloud-not-found = 백업 또는 페어링을 더 이상 사용할 수 없습니다.
error-cloud-server = 클라우드 서비스를 사용할 수 없습니다.
error-cloud-network = 클라우드 서비스에 연결하지 못했습니다.
error-cloud-format = 클라우드 데이터 또는 페어링 코드가 잘못되었습니다.
error-cloud-storage = 저장된 클라우드 세션에 접근할 수 없습니다.
error-cloud-login = 로그인 링크가 잘못되었거나 만료되었습니다.
error-cloud-changed = 백업 중 데이터가 변경되었습니다. 다시 시도하세요.
error-access-paused = 이 액세스 키는 일시 정지되었습니다.
error-cloud-upgrade = 클라우드 서비스가 더 이상 이 버전을 지원하지 않습니다.
error-cloud-quota = 클라우드 백업 한도에 도달했습니다.
error-cloud-plan = 구독이 필요합니다.
error-cloud-backup-missing = 백업을 찾을 수 없습니다.
error-cloud-busy-no-delay = 모든 전송 슬롯이 사용 중입니다. 잠시 후 다시 시도하세요.
error-cloud-busy =
    { $seconds ->
       *[other] 모든 전송 슬롯이 사용 중입니다. { $seconds }초 후 다시 시도하세요.
    }
error-cloud-invalid-code = 로그인 코드가 만료되었거나 잘못되었습니다. 다시 로그인하세요.
error-cloud-corrupt = 백업이 손상되었습니다. 다른 버전을 시도하세요.
error-cloud-invalid-device = 기기 이름이 거부되었습니다. 이름을 확인하고 다시 시도하세요.
error-cloud-invalid-backup = 서버가 백업 파일을 검증하지 못했습니다.
error-cloud-invalid-pairing = 페어링 데이터가 잘못되었습니다. 다시 페어링하세요.
error-cloud-bad-request = 서버가 요청 형식을 거부했습니다.
error-cloud-refresh = 백업은 업로드했지만 목록을 새로 고치지 못했습니다. 목록을 다시 새로 고치세요.
ui-cloud-account = 계정 및 백업
ui-cloud-login = 로그인…
ui-cloud-signout = 로그아웃
ui-cloud-retry-signout = 로그아웃 재시도
ui-cloud-signed-out = 로그아웃 상태
ui-cloud-intro = 호스트, 키, 자격 증명 및 설정을 암호화해 자동 백업합니다. 계정 없이도 모든 기능을 사용할 수 있습니다.
ui-cloud-signed-in = 이 Mac에서 로그인 중
    .windows = 이 PC에서 로그인 중
    .linux = 이 컴퓨터에서 로그인 중
ui-cloud-encryption = 종단 간 암호화
ui-cloud-method = 암호화 방식
ui-cloud-enabled = 활성화됨
ui-cloud-method-note = 업로드 전에 이 Mac에서 백업을 암호화합니다. Rokan은 백업을 읽을 수 없습니다.
    .windows = 업로드 전에 이 PC에서 백업을 암호화합니다. Rokan은 백업을 읽을 수 없습니다.
    .linux = 업로드 전에 이 컴퓨터에서 백업을 암호화합니다. Rokan은 백업을 읽을 수 없습니다.
ui-cloud-recover = 데이터 복구
ui-cloud-recover-note = 새 기기에서 마스터 키를 받으려면 복구 키 또는 로그인된 기기가 필요합니다. 둘 다 없으면 백업을 복호화할 수 없습니다.
ui-cloud-backup = 클라우드 백업
ui-cloud-auto = 자동 백업
ui-cloud-auto-note = 10분 동안 활동이 없으면 최소 1시간 간격으로 변경 사항을 백업합니다. Rokan 잠금 중에는 백업이 일시 정지됩니다.
ui-cloud-last = 마지막 백업
ui-cloud-now = 지금 백업
ui-cloud-uploading = 백업 중…
ui-cloud-success = { $time } · 성공
ui-cloud-failed = { $time } · 실패
ui-cloud-skipped = { $time } · 업로드 안 됨
ui-cloud-never = 아직 백업 없음
ui-cloud-retry-at =
    { $n ->
       *[other] { $time }에 재시도 · 3회 중 { $n }번째
    }
ui-cloud-on-change = 데이터가 변경되면 Rokan이 다시 시도합니다.
ui-cloud-current = 최신 상태 · 백업할 변경 사항 없음
ui-cloud-expired = 세션 만료 · 클라우드 백업 일시 정지
ui-cloud-sign-in-again = 다시 로그인…
ui-cloud-history = 클라우드 백업
ui-cloud-five =
    { $n ->
       *[other] { $n } / 5
    }
ui-cloud-empty = 아직 클라우드 백업이 없습니다.
ui-cloud-retention = 계정당 최대 5개입니다. Rokan은 마지막으로 업로드한 데이터는 4개 버전, 나머지 데이터는 각각 최신 버전을 보관합니다.
ui-cloud-other = 다른 기기
ui-cloud-old-key = 이전 복구 키 필요
ui-cloud-restore-row = 복원…
ui-cloud-delete = 이 백업 삭제
ui-cloud-delete-title = 이 클라우드 백업을 삭제하시겠습니까?
ui-cloud-delete-note = { $time } · { $device } · 되돌릴 수 없음
ui-cloud-devices = 다른 기기
ui-cloud-add = 기기 추가
ui-cloud-add-open = 기기 추가…
ui-cloud-add-note = 복구 단어 24개를 입력하지 않고 페어링 코드로 새 기기에 마스터 키를 전송합니다
ui-cloud-login-title = Rokan 로그인
ui-cloud-login-password = 로그인하려면 잠금 비밀번호를 확인하세요
ui-cloud-finishing = 로그인 마무리 중…
ui-cloud-wait = 로그인 대기 중
ui-cloud-wait-note = 기본 브라우저에서 로그인 페이지를 열었습니다. 링크는 10분 동안 유효합니다.
ui-cloud-reopen = 다시 열기
ui-cloud-open-failed = 로그인 페이지를 열지 못했습니다. 브라우저를 다시 여세요.
ui-cloud-pair-password = 페어링 코드로 새 기기에 마스터 키를 전달합니다. 먼저 잠금 비밀번호를 입력하세요.
ui-cloud-pair-note = 새 기기에서 같은 Rokan 계정으로 로그인하고 클라우드에서 복원 → 페어링 코드 사용을 선택하세요. 아래 QR 코드를 스캔하거나 페어링 코드를 입력하세요.
ui-cloud-qr = 페어링 QR 코드
ui-cloud-number = 페어링 번호
ui-cloud-key = 키
ui-cloud-remaining = 10분간 유효, 1회용 · { $time } 남음
ui-cloud-copy = 페어링 코드 복사
ui-cloud-copy-link = 링크 복사
ui-cloud-copy-failed = 클립보드에 복사하지 못했습니다. 다시 시도하세요.
ui-cloud-timeout = 로그인 시간 초과
ui-cloud-timeout-note = 로그인 요청은 10분 후 만료됩니다
ui-cloud-restart-login = 다시 로그인
ui-cloud-welcome = { $email } 계정으로 로그인됨
ui-cloud-other-data = 이 계정에 다른 기기의 데이터가 있습니다. 해당 기기에서 기기 추가를 선택해 페어링하고 복원하세요.
ui-cloud-upgrade = 업데이트 필요 · 클라우드 백업 일시 정지
ui-cloud-upgrade-note = 클라우드 서비스에서 더 이상 이 버전을 지원하지 않음
ui-cloud-quota = 클라우드 백업 한도 도달
ui-cloud-quota-note = 업로드 한도 도달 · { $time } 이후 다시 백업 가능
ui-cloud-manage = 백업 관리
ui-cloud-paused = { $time } · 일시 정지됨
ui-cloud-failure = 백업 실패 · { $reason }
ui-cloud-done = 백업 완료 · { $time }
ui-cloud-off = 자동 백업 꺼짐
ui-cloud-notice = 클라우드 백업 실패
ui-cloud-notice-note = 3회 연속 실패 · { $reason }
ui-cloud-attention = 조치 필요
ui-cloud-local = 이 Mac의 데이터
    .windows = 이 PC의 데이터
    .linux = 이 컴퓨터의 데이터
ui-cloud-learn = 더 알아보기
ui-cloud-in-backup = 이 백업
ui-cloud-on-mac = 이 Mac의 현재 상태
    .windows = 이 PC의 현재 상태
    .linux = 이 컴퓨터의 현재 상태
ui-cloud-hosts = 호스트
ui-cloud-keys = SSH 키
ui-cloud-secrets = 로그인 정보
ui-cloud-commands = 빠른 명령
ui-cloud-replace = 이 Mac의 모든 데이터를 교체합니다. Rokan을 종료하고 다시 열면 복원이 완료됩니다. 현재 데이터가 자동 저장되어 7일 이내에 복원을 취소할 수 있습니다.
    .windows = 이 PC의 모든 데이터를 교체합니다. Rokan을 종료하고 다시 열면 복원이 완료됩니다. 현재 데이터가 자동 저장되어 7일 이내에 복원을 취소할 수 있습니다.
    .linux = 이 컴퓨터의 모든 데이터를 교체합니다. Rokan을 종료하고 다시 열면 복원이 완료됩니다. 현재 데이터가 자동 저장되어 7일 이내에 복원을 취소할 수 있습니다.
ui-cloud-restart = Rokan을 종료하고 다시 열면 복원이 완료됩니다.
ui-cloud-restart-more = 복원…
ui-cloud-restart-confirm = 복원
ui-cloud-different = 다른 마스터 키 · 별도 데이터
ui-cloud-restart-account = 복원하면 계정에서 로그아웃됩니다. 자동 백업을 사용하려면 다시 로그인해야 합니다.
ui-cloud-undo-words = 복원을 취소하려면 이 Mac의 현재 복구 단어가 필요합니다.
    .windows = 복원을 취소하려면 이 PC의 현재 복구 단어가 필요합니다.
    .linux = 복원을 취소하려면 이 컴퓨터의 현재 복구 단어가 필요합니다.
ui-cloud-restored = 백업에서 복원됨 · { $source }
ui-cloud-saved = 이전 데이터를 저장했습니다. 7일 이내에 복원을 취소할 수 있습니다.
ui-cloud-dismiss = 확인
ui-cloud-undo = 되돌리기…
ui-cloud-undo-title = 이 복원을 되돌리시겠습니까?
ui-cloud-undo-note = 이전 데이터({ $time })로 되돌리고 Rokan을 재시작합니다. 현재 데이터는 로컬 백업으로 저장됩니다.
ui-cloud-undo-confirm = 되돌린 후 재시작
ui-cloud-keys-paused =
    { $n ->
       *[other] 백업의 액세스 키 { $n }개 일시 정지됨
    }
ui-cloud-keys-check = 활성화 전에 접근 범위를 확인하세요
ui-cloud-keys-enable = 모두 활성화
ui-cloud-key-paused = 일시 정지됨
ui-cloud-key-enable = 활성화
ui-cloud-restore = 클라우드에서 복원
ui-cloud-restore-open = 클라우드에서 복원…
ui-cloud-switch-account = 계정 전환
ui-cloud-owner = { $email }의 클라우드 백업
ui-cloud-downloading = 백업 다운로드 중({ $size })…
ui-cloud-no-key = 이 기기에는 아직 이 백업의 마스터 키가 없습니다.
ui-cloud-restore-password = 클라우드 백업을 열려면 이 Mac의 잠금 비밀번호를 입력하세요.
    .windows = 클라우드 백업을 열려면 이 PC의 잠금 비밀번호를 입력하세요.
    .linux = 클라우드 백업을 열려면 이 컴퓨터의 잠금 비밀번호를 입력하세요.
ui-cloud-enter-words = 복구 키 입력
ui-cloud-use-code = 페어링 코드 사용
ui-cloud-code = 페어링 코드
ui-cloud-code-note = 로그인된 기기에서 설정 → 계정 및 백업 → 기기 추가를 선택하세요.
ui-cloud-scan = QR 코드 스캔…
ui-cloud-invalid-pair = 페어링 코드가 잘못되었거나 만료 또는 사용되었습니다. 다른 기기에서 새로 생성하세요.
ui-cloud-shot-timeout = 네트워크 연결 시간 초과.
ui-close-other-tabs = 다른 탭 닫기
ui-close-left-tabs = 왼쪽 탭 닫기
ui-close-right-tabs = 오른쪽 탭 닫기
ui-manage-choose = 호스트 선택
ui-manage-no-hosts = 아직 호스트 없음
ui-manage-no-hosts-note = 호스트를 만들면 서비스, 예약 작업, 로그, 방화벽 및 사이트를 관리할 수 있습니다.
ui-manage-add = 새 호스트
ui-manage-select-host = 호스트 선택
ui-manage-select-note = 왼쪽 위에서 관리할 호스트를 선택하세요.
ui-recovery-reminder = 먼저 복구 키를 저장하세요
ui-recovery-reminder-note = 클라우드 백업은 업로드 전 이 Mac에서 암호화되므로 Rokan이 읽을 수 없습니다. 로그인된 기기가 없으면 새 Mac에서 백업을 열 수 있는 방법은 24단어 복구 키뿐입니다.
    .windows = 클라우드 백업은 업로드 전 이 PC에서 암호화되므로 Rokan이 읽을 수 없습니다. 로그인된 기기가 없으면 새 PC에서 백업을 열 수 있는 방법은 24단어 복구 키뿐입니다.
    .linux = 클라우드 백업은 업로드 전 이 컴퓨터에서 암호화되므로 Rokan이 읽을 수 없습니다. 로그인된 기기가 없으면 새 컴퓨터에서 백업을 열 수 있는 방법은 24단어 복구 키뿐입니다.
ui-recovery-reminder-show = 복구 키 보기

ui-tip-local-terminal = SSH 없이 이 Mac에서 셸을 엽니다.
    .windows = SSH 없이 이 PC에서 셸을 엽니다.
    .linux = SSH 없이 이 컴퓨터에서 셸을 엽니다.
ui-tip-cert-issue = Let's Encrypt로 인증서를 발급합니다. 파일 검증 시 자동 갱신됩니다.
ui-tip-cert-upload = 기존 인증서 체인과 개인 키를 가져옵니다. 자동 갱신되지 않습니다.
ui-tip-cert-renew = 새 인증서를 신청하고 실행 중인 nginx가 이 인증서를 사용하면 다시 불러오기를 시도합니다.
ui-tip-cert-replace = 업로드한 인증서로 교체합니다. 발급된 인증서의 자동 갱신은 중지됩니다.
ui-tip-cert-delete = 호스트에서 인증서와 키를 삭제합니다. 사이트에서 사용 중이면 삭제할 수 없습니다.
ui-tip-jail-readonly = 여기서는 이 규칙을 볼 수만 있습니다.
ui-tip-forward-bind = 127.0.0.1은 루프백, 0.0.0.0은 모든 IPv4 인터페이스에서 수신합니다. 원격 바인딩은 GatewayPorts가 제어합니다.
ui-tip-forward-access = 바인딩 주소로 접근 범위가 결정됩니다. 원격 포워딩에는 서버의 GatewayPorts 설정도 적용됩니다.
ui-tip-jump = 점프 호스트에 먼저 연결한 뒤 대상에 연결합니다(ProxyJump).
ui-tip-proxy = HTTP 또는 SOCKS5 프록시를 통해 호스트에 연결합니다.
ui-tip-keepalive = 유휴 연결이 끊기지 않도록 주기적으로 신호를 보냅니다.
ui-tip-encoding = 호스트 출력 문자가 깨질 때만 변경하세요.
ui-tip-startup = 새 셸마다 자동으로 입력하고 전송합니다.
ui-tip-auth-order = 성공할 때까지 목록 순서대로 시도합니다.
ui-tip-forward-agent = 신뢰하는 호스트에서만 켜세요. 호스트의 root가 키를 사용할 수 있습니다.
ui-tip-deployments = 호스트의 authorized_keys에 설치한 공개 키 기록입니다.
ui-tip-col-load = 1분 평균 부하입니다. CPU 코어 수와 비교하세요.
ui-tip-col-latency = SSH 연결 유지 요청의 왕복 시간입니다.
ui-tip-col-network = 현재 다운로드 및 업로드 속도입니다.
ui-tip-col-auth = 연결에 사용한 인증 방식입니다.
ui-tip-col-uptime = 마지막 부팅 후 경과 시간입니다.
ui-tip-col-mode = Unix 권한 비트. 예시 rwxr-xr-x(소유자, 그룹, 기타).
ui-tip-col-owner = 파일 소유자의 사용자 이름 또는 숫자 ID입니다.
ui-tip-col-pid = 프로세스 ID(PID)입니다.
ui-tip-col-threads = 프로세스의 스레드 수입니다.
ui-tip-col-state = 실행, 대기, 디스크 대기, 좀비 등의 상태입니다.
ui-tip-col-command = 프로세스를 시작한 명령의 기록입니다. 긴 명령은 잘릴 수 있습니다.
ui-tip-jail-attempts = 관찰 기간 내 차단을 유발하는 실패 횟수입니다.
ui-tip-jail-window = 실패 횟수를 집계하는 기간입니다.
ui-tip-jail-duration = 주소 차단이 유지되는 시간입니다.
ui-tip-jail-source = SSH나 사이트 등 규칙을 작동시키는 로그 출처입니다.
ui-tip-fw-listener = 현재 이 포트에서 수신 중인 프로세스입니다.
ui-tip-fw-current = 현재 SSH 연결을 허용하는 규칙입니다. 삭제하면 접근하지 못할 수 있습니다.
ui-tip-fw-raw = 방화벽 규칙 원문입니다. 읽기 전용입니다.
ui-tip-stat-slow = 요청이 5개 이상인 경로를 평균 소요 시간이 긴 순으로 표시합니다.
ui-tip-fw-allow = 일치하는 연결을 허용합니다.
ui-tip-fw-deny = 응답 없이 차단합니다. 상대방은 시간 초과가 발생합니다.
ui-tip-fw-reject = 거부 응답을 보내 차단하므로 상대방의 연결이 즉시 실패합니다.
ui-tip-fw-limit = 출발지별로 새 연결 빈도를 제한하고 초과분을 거부합니다.
ui-tip-fw-drop = 응답 없이 패킷을 폐기합니다.
ui-tip-fw-direction = 인바운드는 이 호스트로 들어오고 아웃바운드는 이 호스트에서 나가는 연결입니다.
ui-tip-fw-zone = 영역은 firewalld 규칙 그룹입니다. 지정된 영역이 없는 인터페이스에는 기본 영역이 적용됩니다.
ui-tip-fw-policy = 일치하는 규칙이 없을 때의 동작입니다.
ui-tip-fw-nat = 외부 포트로 들어오는 트래픽을 이 호스트나 다른 호스트로 전달합니다. SSH 포트 포워딩과 별개입니다.
ui-tip-fw-external = 클라이언트가 연결하는 포트입니다.
ui-tip-jail-recidive = 반복 차단된 주소는 차단 기간이 늘어납니다(fail2ban recidive).
ui-tip-jail-manual = 로그와 무관하게 직접 추가한 차단입니다.
ui-tip-jail-allow = fail2ban은 허용 목록의 주소를 차단하지 않습니다.
ui-tip-root-keys = root의 비밀번호 및 키보드 대화형 로그인을 끕니다. 키 로그인은 가능합니다.
ui-tip-kbd = PAM이나 2차 인증에 자주 쓰이는 대화형 인증입니다.
ui-tip-sshd-match = Match 블록은 사용자나 출발지 주소별로 기본값을 재정의합니다.
ui-tip-issue-http = 포트 80에서 검증 파일을 제공하며 자동 갱신을 지원합니다. 와일드카드 도메인은 지원하지 않습니다.
ui-tip-issue-dns = DNS TXT 레코드로 검증하며 와일드카드 도메인을 지원합니다.
ui-tip-issue-platform = 수동 검증은 갱신마다 새 레코드가 필요합니다. Cloudflare는 레코드 추가 및 자동 갱신이 가능합니다.
ui-tip-issue-staging = Let's Encrypt 스테이징 서비스를 사용합니다. 테스트 인증서는 신뢰되지 않으며 운영 한도에 포함되지 않습니다.
ui-tip-cert-test = 인증서를 교체하지 않고 Certbot으로 갱신을 테스트합니다.
ui-tip-cert-force = 갱신 시기 전에도 즉시 갱신합니다. 발급 한도에 포함됩니다.
ui-tip-cert-issuer = 인증서를 발급한 인증 기관(CA)입니다.
ui-tip-site-proxy = 이 호스트의 앱 등 백엔드로 요청을 전달합니다.
ui-tip-site-static = 사이트 디렉터리에서 파일을 직접 제공합니다.
ui-tip-site-redirect = 방문자를 다른 URL로 리디렉션합니다.
ui-tip-redirect-301 = 영구 이전에 사용합니다. 브라우저와 검색 엔진이 리디렉션을 캐시할 수 있습니다.
ui-tip-redirect-302 = 기존 URL을 유지하는 임시 이전에 사용합니다.
ui-tip-redirect-keep = 기존 경로와 쿼리 문자열을 유지합니다.
ui-tip-real-ip = 신뢰하는 프록시의 X-Forwarded-For 또는 Cloudflare의 CF-Connecting-IP로 방문자 IP를 확인합니다.
ui-tip-origin-direct = 요청이 nginx에 직접 도달하므로 클라이언트 주소가 방문자 주소입니다.
ui-tip-mcp = Claude Code 등 AI 도구가 로컬 MCP 엔드포인트로 Rokan을 호출할 수 있습니다.
ui-tip-cli = rokan 명령용 로컬 서비스입니다. 인증에 ROKAN_KEY를 사용합니다.
ui-tip-ai-key = 허용 범위가 제한된 로컬 AI 도구용 자격 증명입니다.
ui-tip-ai-scope = 이 키로 접근할 수 있는 호스트입니다. 선택한 그룹에 추가된 호스트도 포함됩니다.
ui-tip-key-paused = 기기 ID가 다르면 복원한 키가 일시 정지됩니다. 활성화 전에 권한을 확인하세요.
ui-tip-call-unknown = 명령을 보냈지만 결과가 없습니다. 실행되었거나 아직 실행 중일 수 있습니다.
ui-tip-call-denied = 키의 권한 또는 허용 범위에서 이 호출을 허용하지 않습니다.
ui-tip-secrets = Cloudflare 토큰 등 플랫폼 자격 증명을 저장하고 허용된 명령에 환경 변수로 전달합니다.
ui-tip-option-meta = vim, emacs 등에서 Option 조합 앞에 Esc를 보냅니다.
    .windows = vim, emacs 등에서 Alt 조합 앞에 Esc를 보냅니다.
    .linux = vim, emacs 등에서 Alt 조합 앞에 Esc를 보냅니다.
ui-tip-recovery = 잠금 비밀번호를 잊거나 기기를 바꿀 때 마스터 키를 복구하는 24단어입니다.
ui-tip-known-hosts = 지문을 확인한 호스트입니다. 변경 시 경고합니다.
ui-tip-col-fingerprint = 신원 확인에 사용하는 공개 키의 SHA256 해시입니다.
ui-tip-limit = CPU와 메모리는 임계값을 60초간 초과하면 경고합니다. 디스크는 매번 검사합니다. 0으로 설정하면 꺼집니다.
ui-tip-swap = 물리 메모리가 부족하면 스왑에 메모리 페이지를 저장합니다.
ui-tip-load = 1분, 5분, 15분 평균 부하입니다. CPU 코어 수와 비교하세요.
ui-tip-files-follow = 파일 패널이 터미널의 현재 디렉터리를 따라갑니다.
ui-tip-journal = 서비스 및 시스템 메시지를 모은 systemd 통합 로그입니다.
ui-tip-unit-static = 정적 유닛은 부팅 시 자동 시작을 직접 켤 수 없습니다. 보통 다른 유닛이 시작합니다.
ui-tip-dangling = 저장소 이름이나 태그가 없는 이미지입니다. 컨테이너에서 사용 중일 수 있습니다.
ui-tip-compose-down = 프로젝트의 컨테이너와 네트워크를 중지하고 삭제합니다. 볼륨은 유지됩니다.
ui-tip-compose-rebuild = Compose 구성으로 이미지를 빌드하고 필요하면 컨테이너를 다시 만들어 시작합니다.
ui-tip-image-update = 이 태그의 최신 이미지를 가져옵니다. 실행 중인 컨테이너는 변경되지 않습니다.
ui-tip-container-forward = SSH를 통해 이 컨테이너 포트를 로컬 포트에 매핑합니다.
ui-tip-anonymous-volume = 컨테이너와 함께 이름을 지정하지 않고 만든 볼륨입니다.
ui-tip-health = 컨테이너 자체 검사입니다. 실패는 서비스 이상을 뜻합니다.
ui-tip-container-enter = 컨테이너 안에서 터미널을 엽니다(docker exec).
ui-tip-bench-ratio = 멀티 코어 점수를 싱글 코어 점수로 나눈 값입니다. 코어 수에 가까울수록 확장성이 좋습니다.
ui-tip-host-terminal = 이 호스트에 연결하고 터미널 세션을 엽니다.
ui-tip-host-files = 이 호스트의 파일을 탐색하고 전송합니다.
ui-tip-host-forward = 이 호스트에 포트 포워딩을 만듭니다.
ui-tip-key-unused = 이 키를 참조하는 호스트가 없습니다.
ui-tip-key-pending = 활성 상태인 검증된 배포가 없습니다.
ui-tip-key-deployed = 하나 이상의 호스트에 철회되지 않은 검증된 배포가 있습니다.
ui-tip-key-weak = 정책상 모든 DSA 키와 3072비트 미만 RSA 키는 사용할 수 없습니다. 새 키를 생성하세요.
ui-tip-command-bar = 터미널 아래에서 명령을 편집하고 Return으로 전송하세요.
    .windows = 터미널 아래에서 명령을 편집하고 Enter로 전송하세요.
    .linux = 터미널 아래에서 명령을 편집하고 Enter로 전송하세요.
ui-tip-end-session = 호스트에서 유지 중인 세션을 종료하고 그 안의 프로그램을 중지합니다.
ui-tip-duplicate-session = 새 탭에서 같은 연결을 엽니다.
ui-tip-forward-listen = 연결을 수신하는 주소입니다.
ui-tip-forward-target = 트래픽을 전달할 대상 주소입니다.
ui-tip-stat-pv = 식별된 크롤러를 제외한 상태 코드 400 미만의 페이지 요청 수입니다.
ui-tip-stat-uv = 식별된 크롤러를 제외한 고유 IP와 User-Agent 조합의 추정치입니다.
ui-tip-stat-ips = 식별된 크롤러를 제외한 고유 출발지 IP 수의 추정치입니다.
ui-tip-level-alert = CPU와 메모리는 임계값 초과가 60초 지속되면 경고하고 임계값 이하로 60초 유지되면 해제합니다. 디스크는 매번 평가합니다.
ui-tip-proc-end = TERM을 보내 정상 종료를 요청합니다.
ui-tip-proc-kill = KILL을 보내 정리 작업 없이 즉시 중지합니다.
ui-tip-bar-high = 현재 사용률이 75% 이상이고 경고 임계값 미만입니다.
ui-tip-bar-alert = 현재 사용률이 경고 임계값에 도달했습니다.

ui-import-source-finalshell = FinalShell
ui-import-source-json = JSON

ui-local-shell = 로컬 셸
ui-local-shell-hint = 자동: PowerShell 7이 설치되어 있으면 pwsh를 사용하고, 그렇지 않으면 Windows PowerShell을 사용합니다
ui-local-shell-auto = 자동
ui-local-shell-powershell = Windows PowerShell
ui-local-shell-cmd = 명령 프롬프트
ui-local-shell-wsl = WSL

ui-container-duration-second = { $n }초
ui-container-duration-minute = { $n }분
ui-container-duration-hour = { $n }시간
ui-container-duration-day = { $n }일
ui-container-duration-week = { $n }주
ui-container-duration-month = { $n }개월
ui-container-duration-year = { $n }년

plugin-confirm-title-install = { $name } 설치
plugin-confirm-title-reinstall = { $name } 다시 설치
plugin-confirm-title-update = { $name } 업데이트
plugin-confirm-install = 설치
plugin-confirm-reinstall = 다시 설치
plugin-confirm-update = 업데이트
plugin-confirm-counting = { $action }({ $seconds })
plugin-confirm-wait = { $seconds }초 후 확인할 수 있습니다
plugin-confirm-no-scripts = 스크립트 없음
plugin-confirm-version = 버전
plugin-confirm-author = 작성자
plugin-confirm-source = 출처
plugin-confirm-file = 파일
plugin-confirm-official = 공식
plugin-confirm-local = 로컬 파일
plugin-confirm-warn-local = 로컬 파일에서 가져왔으며 Rokan의 검토를 거치지 않았습니다. 위험은 사용자가 부담합니다
plugin-confirm-warn-local-detail = 작성자, 권한, 설명은 모두 플러그인이 스스로 밝힌 내용이며 Rokan이 확인하지 않았습니다.
plugin-confirm-warn-root = root로 실행되는 스크립트가 포함되어 있습니다
plugin-confirm-warn-root-detail = 스크립트는 선택한 호스트에서 실행되며 Rokan은 스크립트의 동작을 제한하지 않습니다.
plugin-confirm-will-install = 이 플러그인이 수행하는 작업
plugin-confirm-will-update = 이 업데이트가 수행하는 작업
plugin-confirm-packages = 시스템 패키지 설치
plugin-confirm-services = 서비스 활성화 및 시작
plugin-confirm-network = 네트워크에서 다운로드
plugin-confirm-docker = Docker 사용
plugin-confirm-system-files = 시스템 구성 파일 변경
plugin-confirm-users = 시스템 사용자 생성
plugin-confirm-scheduled = 예약 작업 추가
plugin-confirm-declared = 플러그인이 밝힌 내용
plugin-confirm-files-title = { $name } { $version }의 파일
plugin-confirm-files-footer = 읽기 전용입니다. 내용은 곧 업로드하여 실행할 파일과 같습니다.
plugin-confirm-files-compared = { $version }과(와) 비교, 변경 { $n }
plugin-confirm-files-unknown = 비교 불가 { $n }
plugin-confirm-files-gone = 제거됨 { $n }
plugin-confirm-files-differ = 패키지 내용이 변경되었지만 파일별로 비교할 수 없음
plugin-confirm-role-server = 호스트에서 root로 실행: 설치, 업데이트, 제거, 페이지 데이터 읽기, 작업 실행
plugin-confirm-role-module = 스크립트가 불러오면 호스트에서 root로 실행
plugin-confirm-role-ui = 이 컴퓨터에서 실행되며 네트워크, 파일, 자격 증명에 접근할 수 없음. 이 버전에서는 사용하지 않음
plugin-confirm-role-ui-loaded = 이 컴퓨터에서 실행되며 네트워크, 파일, 자격 증명에 접근할 수 없음(이 버전에서는 사용하지 않음). 스크립트가 불러오면 호스트에서 root로 실행됨
plugin-confirm-role-manifest = 매니페스트: 시스템 패키지, 서비스, 포트, 페이지
plugin-confirm-role-icon = 아이콘
plugin-confirm-role-other = 기타 파일. 스크립트가 읽거나 실행할 수 있음
plugin-confirm-file-new = 추가됨
plugin-confirm-file-changed = 변경됨
plugin-confirm-file-same = 변경 없음
plugin-confirm-file-unknown = 비교할 수 없음
plugin-confirm-binary = 텍스트 파일이 아닙니다. 크기 { $size }, SHA-256 { $sha256 }
plugin-confirm-ports-unread = 방화벽 상태를 아직 알 수 없습니다. 설치 후 플러그인 페이지에서 포트를 허용할 수 있습니다.
plugin-confirm-ports-none = 이 호스트에는 Rokan이 관리할 수 있는 방화벽이 없습니다.
plugin-confirm-ports-off = 방화벽이 꺼져 있어 허용할 필요가 없습니다.
plugin-confirm-ports-read-only = 지금은 방화벽 규칙을 변경할 수 없습니다. 설치 후 플러그인 페이지에서 포트를 허용할 수 있습니다.
plugin-confirm-port-open = 허용됨
plugin-confirm-port-limited = { $source }에 허용됨
plugin-confirm-install-on = 호스트 { $n }대에 설치
plugin-confirm-update-on = 호스트 { $n }대 업데이트
plugin-confirm-repository = 패키지 소스 추가
plugin-confirm-repository-key = 서명 키는 플러그인에 포함
plugin-confirm-new-key = 소스의 키 교체
plugin-confirm-new-key-hosts = 공식 소스를 추가한 호스트
plugin-confirm-theme = 색상 테마 추가
plugin-confirm-command = 빠른 명령 추가
plugin-confirm-script = 스크립트 실행
plugin-confirm-role-key = 패키지 소스의 공개 키
plugin-confirm-role-theme = 색상 테마
plugin-confirm-files-offered = 읽기 전용입니다. 내용은 Rokan이 제공하는 패키지와 같습니다.

plugin-list-checking = 확인 중
plugin-list-not-installed = 설치 안 됨
plugin-list-installed = 설치됨
plugin-list-available = { $version }(으)로 업데이트 가능
plugin-list-unsupported = 이 호스트에서 지원되지 않음
plugin-list-needs-managers = { $managers } 필요
plugin-list-needs-docker = Docker 및 Docker Compose 필요
plugin-list-needs-systemd = systemd 필요
plugin-list-or-two = { $a } 또는 { $b }
plugin-list-or-three = { $a }, { $b } 또는 { $c }
plugin-list-installing = 설치 중
plugin-list-updating = { $version }(으)로 업데이트 중
plugin-list-uninstalling = 제거 중
plugin-list-install-failed = 설치 실패
plugin-list-update-failed = 업데이트 실패
plugin-list-uninstall-failed = 제거 실패
plugin-list-still-using = { $version } 계속 사용 중
plugin-list-damaged = 손상됨
plugin-list-damaged-note = 설치 기록을 읽을 수 없음
plugin-list-newer-rokan = 더 높은 버전의 Rokan 필요
plugin-list-version = 플러그인 버전 { $version }
plugin-list-version-unknown = 플러그인 버전 알 수 없음
plugin-list-files = 플러그인 파일 보기
plugin-list-uninstall = 제거
plugin-list-force-remove = 강제 제거
plugin-choice-official = { $version } · 공식 소스
plugin-choice-system = 시스템 기본
plugin-list-update = 업데이트 가능
plugin-error-step-prepare = 준비
plugin-error-step-repository = 패키지 소스 추가
plugin-error-step-packages = 시스템 패키지 설치
plugin-error-step-packages-check = 시스템 패키지 확인
plugin-error-step-install = 설치 스크립트 실행
plugin-error-step-services = 서비스 시작
plugin-error-step-update = 업데이트 스크립트 실행
plugin-error-step-switch = 버전 전환
plugin-error-step-stop = 서비스 중지
plugin-error-step-uninstall = 제거 스크립트 실행
plugin-error-step-remove-packages = 시스템 패키지 제거
plugin-error-step-remove = 플러그인 제거
plugin-error-step-action = 작업 실행
plugin-error-failed =
    { $task ->
        [install] 설치 실패: { $reason }
        [update] { $version } 업데이트 실패: { $reason }
        [uninstall] 제거 실패: { $reason }
       *[action] 작업 실패: { $reason }
    }
plugin-error-see-output =
    { $task ->
        [install] 설치에 실패했습니다. 출력을 확인하세요.
        [update] { $version } 업데이트에 실패했습니다. 출력을 확인하세요.
        [uninstall] 제거에 실패했습니다. 출력을 확인하세요.
       *[action] 작업에 실패했습니다. 출력을 확인하세요.
    }
plugin-error-cancelled =
    { $task ->
        [install] 설치가 취소되었습니다.
        [update] 업데이트가 취소되었습니다.
        [uninstall] 제거가 취소되었습니다.
       *[action] 작업이 취소되었습니다.
    }
plugin-error-interrupted =
    { $task ->
        [install] 설치가 중단되었습니다.
        [update] { $version } 업데이트 실패: 작업이 중단되었습니다.
        [uninstall] 제거가 중단되었습니다.
       *[action] 작업이 중단되었습니다.
    }
plugin-error-interrupted-detail = 에이전트가 중지되었거나 다시 시작되었습니다.
plugin-error-retry-from = 다시 시도하면 “{ $step }”부터 계속합니다.
plugin-error-cancelled-detail = “{ $step }”에서 멈췄습니다. 설치된 시스템 패키지는 호스트에 남아 있습니다.
plugin-error-update-detail = “{ $step }”에서 멈췄습니다. { $version }은(는) 계속 사용할 수 있지만 시스템이 이전 버전과 새 버전의 중간 상태일 수 있습니다.
plugin-error-uninstall-detail = 플러그인 페이지의 데이터와 작업은 더 이상 사용할 수 없습니다. 다시 시도하면 제거할 때 선택한 항목을 그대로 사용합니다.
plugin-error-upgrade = 먼저 시스템 전체를 업그레이드해야 합니다.
plugin-error-upgrade-detail = 이 호스트에는 업그레이드 대기 중인 패키지가 있으며 pacman은 일부만 업그레이드하는 것을 지원하지 않습니다.
plugin-error-start = { $unit }을(를) 시작할 수 없습니다.
plugin-error-stop = { $unit }을(를) 중지할 수 없습니다.
plugin-error-script-failed = 스크립트가 오류를 보고했습니다.
plugin-error-script-faulty = 플러그인 스크립트에서 오류가 발생했습니다.
plugin-error-script-author = 출력을 플러그인 작성자에게 전달하세요.
plugin-error-timeout = 스크립트 실행 시간이 30분을 넘어 종료했습니다.
plugin-error-timeout-short = 스크립트 실행 시간이 30초를 넘어 종료했습니다.
plugin-error-stopped = 취소되었거나 에이전트가 중지되었습니다.
plugin-error-system = 호스트에서 작업에 실패했습니다.
plugin-error-source = 공식 소스를 사용할 수 없습니다. 출력을 확인하세요.
plugin-error-official = 플러그인 ID “{ $id }”은(는) 공식 플러그인의 것입니다. 로컬 파일로 공식 플러그인을 바꿀 수 없습니다.
plugin-error-older = { $name } { $installed }이(가) 설치되어 있으며 이 파일의 버전은 { $version }입니다. 더 낮은 버전은 설치할 수 없습니다.
plugin-error-package = 이 파일은 올바른 플러그인 패키지가 아닙니다.
plugin-error-needs-managers = 이 플러그인에는 { $managers }이(가) 필요합니다.
plugin-error-needs-docker = Docker 및 Docker Compose를 설치해야 합니다.
plugin-error-needs-agent = 이 플러그인에는 에이전트 { $version } 이상이 필요합니다. Rokan을 업데이트하면 호스트의 에이전트도 함께 업데이트됩니다.
plugin-error-needs-systemd = 이 플러그인에는 systemd가 필요합니다.
plugin-error-refused-release = 공식 소스에는 이 호스트의 시스템에 맞는 이 버전이 없습니다.
plugin-error-refused-installed = { $name } { $version }이(가) 이미 설치되어 있으며 선택한 버전과 일치하지 않습니다.
plugin-error-refused-repository = { $path }에 이 패키지 소스가 이미 설정되어 있습니다.
plugin-error-refused-kept = { $path }은(는) 이전 설치에서 남은 파일입니다. 그때 설치한 버전을 선택하세요.
plugin-error-scripts = 이 플러그인에는 스크립트가 있지만 root로 실행하는 것이 확인되지 않았습니다.
plugin-error-state =
    { $state ->
        [installing] 다른 기기에서 { $name }을(를) 설치하고 있습니다. 새로 고친 후 다시 시도하세요.
        [updating] 다른 기기에서 { $name }을(를) 업데이트하고 있습니다. 새로 고친 후 다시 시도하세요.
        [uninstalling] 다른 기기에서 { $name }을(를) 제거하고 있습니다. 새로 고친 후 다시 시도하세요.
        [install_failed] { $name } 설치에 실패한 상태여서 이 작업을 할 수 없습니다. 새로 고친 후 다시 시도하세요.
        [update_failed] { $name } 업데이트에 실패한 상태여서 이 작업을 할 수 없습니다. 새로 고친 후 다시 시도하세요.
        [uninstall_failed] { $name } 제거에 실패한 상태여서 이 작업을 할 수 없습니다. 새로 고친 후 다시 시도하세요.
        [damaged] { $name }의 설치 기록이 손상되어 이 작업을 할 수 없습니다. 새로 고친 후 다시 시도하세요.
       *[installed] { $name }이(가) 이미 설치되어 있습니다. 새로 고친 후 다시 시도하세요.
    }

plugin-page-started = 시작됨
plugin-page-oneshot = 상주 프로세스 없음
plugin-page-not-found = 찾을 수 없음
plugin-page-names-unread = 일부 항목을 읽을 수 없습니다.
plugin-page-names-invalid = 이름이 올바르지 않거나 중복된 항목은 표시되지 않습니다.
plugin-page-truncated = 결과가 잘렸습니다. 최대 { $rows }행, 값마다 최대 { $bytes }바이트까지 표시합니다.
plugin-page-row-chars = 이름에 지원되지 않는 문자가 있어 여기에서 작업할 수 없음
plugin-page-row-name = 이름이 없거나 너무 길거나 중복되어 여기에서 작업할 수 없음
plugin-page-port-closed = 허용 안 됨
plugin-page-port-unknown = 확인할 수 없음
plugin-page-port-off = 방화벽이 꺼져 있음
plugin-page-port-none = Rokan이 관리할 수 있는 방화벽 없음
plugin-page-open = 허용
plugin-page-open-port = { $port } 허용
plugin-page-rules-locked = 지금은 방화벽 규칙을 변경할 수 없습니다.
plugin-page-unread = 먼저 현재 데이터를 읽어야 합니다.
plugin-page-log-unavailable = 로그에서는 /var/log와 그 바로 아래 폴더에 있는 압축되지 않은 파일만 볼 수 있습니다.
plugin-page-row-title = { $action } “{ $row }”
plugin-page-row-question = { $action } “{ $row }”?
plugin-page-rule-chars = { $chars }만 포함할 수 있음
plugin-page-rule-and = { $a }, { $b }
plugin-page-rule-space = 공백
plugin-page-rule-min = { $n }자 이상
plugin-page-rule-max = { $n }자 이하
plugin-page-rule-length = { $min }~{ $max }자
plugin-page-rule-optional = 비워 둘 수 있음
plugin-page-rule-empty = 비워 둘 수 없음
plugin-page-rule-control = 제어 문자를 포함할 수 없음
plugin-page-rule-number = { $min }~{ $max } 사이의 정수
plugin-page-rule-choice = 하나를 선택해야 함
plugin-task-running =
    { $task ->
        [install] { $name } 설치 중…
        [update] { $name } 업데이트 중…
        [uninstall] { $name } 제거 중…
       *[action] “{ $name }” 실행 중…
    }
plugin-task-done =
    { $task ->
        [install] { $name } 설치를 완료했습니다.
        [update] { $name } 버전을 { $version }(으)로 업데이트했습니다.
        [uninstall] { $name } 제거를 완료했습니다.
       *[action] “{ $name }” 작업을 완료했습니다.
    }
plugin-task-leave =
    { $task ->
        [install] 이 페이지를 나가거나 연결을 끊어도 호스트에서 설치가 계속됩니다.
        [update] 이 페이지를 나가거나 연결을 끊어도 호스트에서 업데이트가 계속됩니다.
        [uninstall] 이 페이지를 나가거나 연결을 끊어도 호스트에서 제거가 계속됩니다.
       *[action] 이 페이지를 나가거나 연결을 끊어도 호스트에서 작업이 계속됩니다.
    }
plugin-task-leave-closed = { $leave } { $reason }.
plugin-task-closed-packages = 패키지 관리자가 실행되는 동안에는 취소할 수 없습니다
plugin-task-closed-switch = 버전을 전환하는 동안에는 취소할 수 없습니다
plugin-task-closed-remove = 플러그인을 제거하는 동안에는 취소할 수 없습니다
plugin-task-cancelling = 취소 중
plugin-task-lost = 작업 출력이 중단되었습니다.
plugin-task-lost-detail = 작업이 호스트에서 아직 실행 중일 수 있습니다. 새로 고치면 다시 읽습니다.
plugin-task-steps = 단계
plugin-task-steps-retry = 다시 시도할 때 실행할 단계
plugin-task-remove-data = 플러그인 데이터도 삭제
plugin-task-busy = { $name } 플러그인 작업이 실행 중입니다
plugin-task-cancel = 플러그인 작업 취소
plugin-task-label-install = 플러그인 설치
plugin-task-label-update = 플러그인 업데이트
plugin-task-label-uninstall = 플러그인 제거
plugin-task-label-action = 플러그인 작업 실행
plugin-refused = 에이전트가 이 플러그인 작업을 거부했습니다
plugin-list-from-file = 파일에서 설치
plugin-notice-damaged = { $name } 설치 기록이 손상되었습니다
plugin-notice-damaged-detail = 호스트에서 이 플러그인의 상태나 파일을 읽을 수 없어 사용, 다시 시도, 업데이트를 할 수 없습니다. 플러그인 등록을 제거하면 다시 설치할 수 있습니다. { $name } 및 해당 데이터에는 영향을 주지 않습니다.
plugin-notice-newer = { $name }에는 더 높은 버전의 Rokan이 필요합니다
plugin-notice-newer-detail = 이 플러그인은 더 높은 버전의 Rokan에서 설치되어 이 버전에서는 읽을 수 없습니다. Rokan을 업데이트하면 계속 사용할 수 있으며, 제거할 수도 있습니다.
plugin-confirm-files-installed = 읽기 전용. 내용은 호스트에 설치된 버전과 같습니다.
plugin-uninstall-title = { $name } 플러그인을 제거하시겠습니까?
plugin-uninstall-message = ‘{ $host }’에서 이 플러그인과 해당 페이지를 제거합니다. 아래 항목은 선택한 경우에만 실행됩니다.
plugin-uninstall-services = 서비스 중지 및 비활성화
plugin-uninstall-services-detail = { $units }. 이 서비스를 사용하는 앱은 연결할 수 없게 됩니다.
plugin-uninstall-packages = 시스템 패키지 제거
plugin-uninstall-packages-detail = { $packages }. 함께 설치된 다른 패키지와 구성 파일은 유지됩니다.
plugin-uninstall-data = 플러그인 데이터 삭제
plugin-uninstall-data-detail = 플러그인이 에이전트 데이터 디렉터리에 저장한 파일이며, 삭제 후에는 복구할 수 없습니다.
plugin-uninstall-with-data = 제거 및 데이터 삭제
plugin-force-title = { $name } 플러그인을 강제로 제거하시겠습니까?
plugin-force-message = 플러그인 등록 정보와 해당 페이지만 제거합니다. 제거 스크립트를 실행하지 않고, 서비스를 중지하지 않으며, 시스템 패키지를 제거하지 않습니다. 플러그인이 설치한 내용은 호스트에 남아 있을 수 있으며 더 이상 Rokan에서 관리하지 않습니다.
plugin-force-with-data = 강제 제거 및 데이터 삭제
plugin-dialog-file = 이 파일을 설치할 수 없음
plugin-dialog-unreadable = 선택한 파일을 읽을 수 없습니다.
plugin-dialog-unsupported = 이 호스트는 { $name } 플러그인을 지원하지 않음
plugin-dialog-busy-detail = 현재 작업이 완료된 후 다시 시도하십시오. 변경된 내용은 없습니다.
plugin-dialog-changed = 플러그인 상태가 변경됨
plugin-dialog-changed-detail = { $name } 플러그인이 다른 기기에서 변경되었습니다. 새로 고친 후 다시 시도하십시오.
plugin-dialog-failed =
    { $task ->
        [install] { $name } 플러그인을 설치할 수 없음
        [update] { $name } 플러그인을 업데이트할 수 없음
       *[uninstall] { $name } 플러그인을 제거할 수 없음
    }
plugin-dialog-upload = 플러그인 패키지를 ‘{ $host }’에 업로드하지 못했습니다. 변경된 내용은 없습니다.

agent-uninstall-plugins = { $names } 소프트웨어는 유지됩니다. Rokan의 관리가 중단되고 Rokan 디렉터리의 플러그인 데이터가 삭제됩니다.
agent-uninstall-plugins-unknown = 플러그인 목록을 읽을 수 없습니다. 설치된 소프트웨어는 유지되지만 관리가 중단되고 Rokan 디렉터리의 플러그인 데이터가 삭제됩니다.

plugin-confirm-id = 플러그인 ID
plugin-confirm-replaces = 설치된 플러그인 ‘{ $name }’({ $author })을 대체합니다
plugin-confirm-new-services = 추가 서비스

plugin-page-gone = 플러그인 또는 행이 변경되어 양식을 닫았습니다.
plugin-page-unknown = 결과를 알 수 없습니다. 현재 상태를 확인한 후 다시 시도하십시오.
plugin-port-moved = 현재 { $current } 포트를 사용하므로 { $port } 포트를 열지 않았습니다.
plugin-port-stopped = 자동 열기가 중단되었습니다. 방화벽에서 다음 포트를 확인하십시오. { $ports }.
plugin-port-note = 방화벽만 변경됩니다. 플러그인에는 영향이 없습니다.
plugin-home-host = 호스트
plugin-home-local = 이 컴퓨터
plugin-home-hosts = 호스트 { $n }대
plugin-home-progress = { $task } · { $done } / { $total }대
plugin-home-failed = { $n }대 실패
plugin-home-updating = 업데이트 중
plugin-home-removing = 삭제 중
plugin-home-uploading = 패키지 업로드 중
plugin-home-install-on = 호스트에 설치
plugin-home-offline = 연결되지 않은 호스트 { $n }대는 표시되지 않음
plugin-home-unread = { $names }의 플러그인을 읽을 수 없어 표시되지 않음
plugin-home-when-official = 공식 소스를 선택한 경우
plugin-home-services = 서비스 관리
plugin-home-ports = 포트 사용
plugin-home-root = root로 스크립트 실행
plugin-home-here = 이 컴퓨터에서
plugin-home-run-code = 코드 실행
plugin-home-use-network = 네트워크 접근
plugin-home-yes = 예
plugin-home-no = 아니요
plugin-home-supports = 지원
plugin-home-checked = 플러그인 카탈로그 확인: { $time }
plugin-home-check-failed = 플러그인 카탈로그를 업데이트할 수 없습니다.
plugin-home-check-shown = { $time }의 카탈로그를 표시합니다.
plugin-home-check-embedded = Rokan에 포함된 플러그인을 표시합니다.
plugin-home-empty = 플러그인 없음
plugin-home-no-match = 일치하는 플러그인 없음
plugin-target-install = 설치 대상
plugin-target-update = 업데이트
plugin-target-count = { $n }대 선택됨
plugin-target-offline = 연결되지 않음
plugin-target-no-agent = 에이전트 설치 안 됨
plugin-target-old-agent = 에이전트 업데이트 필요
plugin-target-busy = 사용 중
plugin-target-unread = 읽을 수 없음
plugin-target-no-source = 공식 소스 없음
plugin-target-no-version = 공식 소스에 { $version } 없음
plugin-target-has = { $name } { $version } 있음
plugin-target-repository = 이 패키지 소스 있음
plugin-target-keep = { $version } 선택 필요
plugin-target-keep-any = 이전 버전 선택 필요
plugin-version-label = { $name } 버전
plugin-version-hint = 설치 후에는 주 버전을 바꿀 수 없습니다. 부 버전은 시스템과 함께 업데이트됩니다.
plugin-remove = 삭제
plugin-remove-title = { $name }을(를) 삭제할까요?
plugin-remove-message = ‘모양’에서 이 플러그인의 { $theme }을(를) 사용 중입니다. 삭제하면 기본 색상 테마로 바뀝니다.

plugin-view-section = 플러그인
plugin-view-more = 추가 작업
plugin-view-name = 이름
plugin-view-summary = 요약
plugin-view-source = 출처
plugin-view-version = 플러그인 버전
plugin-view-status = 상태
plugin-view-services = 서비스
plugin-view-unit = 유닛
plugin-view-description = 설명
plugin-view-ports = 포트
plugin-view-use = 용도
plugin-view-current = 사용 중
plugin-view-firewall = 방화벽
plugin-view-in-firewall = 방화벽에서 보기
plugin-view-logs = 로그
plugin-view-in-logs = 로그에서 보기
plugin-view-read-at = { $time }에 읽음
plugin-view-reading = 읽는 중…
plugin-view-unreadable = 읽을 수 없습니다.
plugin-view-empty = 항목 없음
plugin-view-choose = 선택 안 함
plugin-view-refused = 호스트가 이 작업을 완료하지 못했습니다:
plugin-view-output = 출력
plugin-view-output-hide = 출력 숨기기
plugin-view-files = 파일
plugin-view-file = 보기
plugin-view-open-port = 설치 후 방화벽에서 허용
plugin-view-ready = 이제 확인할 수 있습니다
plugin-view-start = 시작
plugin-view-stop = 중지…
plugin-view-restart = 다시 시작…

ui-route-open = 경로 테스트…
ui-route-title = 경로 테스트
ui-route-start = 시작점
ui-route-end = 종점
ui-route-method = 방식
ui-route-swap = 시작점과 종점 바꾸기
ui-route-type-address = 주소 입력…
ui-route-address-placeholder = IP 주소 또는 도메인 이름
ui-route-use-tcp = TCP로 전환
ui-route-update-agent = 에이전트 업데이트
ui-route-download = 다운로드
ui-route-restart = 다시 시작
route-out = 가는 경로
route-back = 오는 경로
route-column-hop = 홉
route-column-address = 주소
route-column-loss = 손실
route-column-average = 평균 ms
route-column-min = 최소 ms
route-column-max = 최대 ms
route-column-jitter = 지터 ms
route-no-answer = 응답 없음
route-answers = { $address }  응답 { $n }
route-running = 진행 중 · { $time }
route-stopped = 중지됨 · { $time }
route-hops = 홉 수 { $n }
route-loss = 손실 { $loss }%
route-port-closed = 포트 닫힘
route-end-silent = 종점 응답 없음
route-end-missed = 종점에 도달하지 못함
route-busy = 호스트에서 다른 테스트를 실행 중입니다
route-lost = { $host } 연결 끊김
route-lost-kept = { $host } 연결 끊김 · 끊기기 전 결과 표시
route-fault-resolve = { $target }을(를) 확인할 수 없음
route-fault-address = { $target }은(는) 단일 호스트의 주소가 아님
route-fault-network = { $target }(으)로 보낼 수 없습니다. 네트워크가 없거나 이 주소로 가는 경로가 없습니다
route-fault-denied = 시스템에서 ICMP 테스트를 허용하지 않습니다
route-fault-denied-icmp = 시스템에서 ICMP 테스트를 허용하지 않습니다. TCP를 사용해 보세요
route-fault-denied-tcp = 시스템에서 TCP 테스트를 허용하지 않습니다. ICMP를 사용해 보세요
route-same = 시작점과 종점이 같아 테스트할 수 없음
route-not-host = 종점이 연결된 호스트가 아니어서 오는 경로를 테스트할 수 없음
route-no-address = 이 컴퓨터의 공인 주소를 알 수 없어 테스트할 수 없음
route-back-offline = { $host }에 연결하면 오는 경로를 테스트할 수 있음
route-offline = { $host } 연결 안 됨
route-needs-agent = { $host }에 에이전트가 설치되지 않음
route-needs-update = { $host }의 에이전트 업데이트 필요
route-agent-pending = { $host }의 에이전트가 준비되지 않음
route-unsupported = { $host }에서 에이전트를 지원하지 않음
route-missing = 호스트에서 시작하는 경로 테스트는 에이전트가 실행합니다. 시작점이 이 컴퓨터이면 필요하지 않습니다.
route-hint-placeholder = 도메인이 프록시 소프트웨어의 임시 주소 { $address }(으)로 확인되었습니다. 아래 결과는 실제 경로가 아닙니다.
route-hint-intercepted = 로컬 네트워크의 프록시가 이 주소로 가는 연결을 가로챘습니다. 아래 결과는 실제 경로가 아닙니다.
route-hint-jump-start = 이 호스트는 점프 호스트 { $host }을(를) 거쳐 연결되므로 시작점을 해당 점프 호스트로 설정했습니다.
route-hint-jump-direct = 이 호스트는 점프 호스트 { $host }을(를) 거쳐 연결됩니다. 아래는 이 컴퓨터에서 직접 가는 경로이며 실제 연결 경로가 아닙니다.
route-hint-bench = { $host }에서 벤치마크를 실행 중입니다. 지연 시간과 손실이 높게 나올 수 있습니다.
route-hint-bench-local = 이 컴퓨터에서 벤치마크를 실행 중입니다. 지연 시간과 손실이 높게 나올 수 있습니다.
route-hint-proxy = 이 호스트는 프록시를 거쳐 연결됩니다. 아래는 프록시를 거치지 않는 경로입니다.
route-hint-end-jump =
    { $side ->
        [back] 오는 경로의 종점은 점프 호스트 { $host }의 주소이며 이 컴퓨터가 아닙니다.
       *[out] 종점은 점프 호스트 { $host }의 주소이며 이 컴퓨터가 아닙니다.
    }
route-hint-end-proxy =
    { $side ->
        [back] 오는 경로의 종점은 프록시의 주소이며 이 컴퓨터가 아닙니다.
       *[out] 종점은 프록시의 주소이며 이 컴퓨터가 아닙니다.
    }
route-hint-silent = 종점이 ICMP에 응답하지 않습니다. 호스트에서 ping을 차단했을 수 있습니다.
route-hint-loss = 손실이 { $hop }번째 홉에서 시작해 종점까지 이어집니다.
route-hint-far = { $hop }번째 홉까지 테스트했지만 종점에 도달하지 못했습니다.
route-hint-cut = { $hop }번째 홉 이후로 응답이 없습니다. 경로가 여기서 끊겼거나 이후의 라우터와 호스트가 응답하지 않습니다.
route-hint-cut-all = 도중에 응답이 전혀 없습니다. 경로가 시작점 근처에서 끊겼거나 라우터와 호스트가 응답하지 않습니다.
route-hint-blocked = { $hop }번째 홉에서 종점에 도달할 수 없다고 알렸습니다. 경로가 여기서 끊깁니다.
route-hint-limited = { $hop }번째 홉에 손실이 있지만 종점에는 없습니다. 대개 라우터가 응답을 제한하는 것이며 연결에는 영향이 없습니다.
route-copy-note = 이 컴퓨터의 공인 주소가 포함될 수 있음
route-column-network = 네트워크
route-network-lan = 로컬 네트워크
route-network-carrier = 통신사 내부망
route-networks-missing = 네트워크 이름 데이터 다운로드 안 됨 · 5.3 MB, 제공 DB-IP
route-networks-downloading = 네트워크 이름 데이터 다운로드 중 · { $percent }%
route-networks-unreachable = 네트워크 이름 데이터를 다운로드할 수 없음: download.db-ip.com에 연결할 수 없음
route-networks-unusable = 네트워크 이름 데이터를 다운로드할 수 없음: 사용할 수 없는 파일
route-networks-unsaved = 네트워크 이름 데이터를 다운로드할 수 없음: 파일을 저장할 수 없음
route-networks-ready = 네트워크 이름 데이터 제공 DB-IP · { $year }년 { $month }월

latency-empty = 이 호스트의 에이전트가 대상까지의 지연 시간, 지터, 손실을 계속 측정합니다.
latency-needs-agent = 지연 시간 모니터링은 에이전트가 수행합니다.
latency-needs-update = 에이전트 버전이 오래되어 지연 시간 모니터링을 지원하지 않습니다.
latency-add = 대상 추가…
latency-full = 대상 수가 한도({ $max })에 도달했습니다
latency-target = 대상
latency-last-hour = 최근 1시간
latency-loss = 손실
latency-delay = 지연 시간
latency-range-hour = 1시간
latency-range-day = 24시간
latency-range-week = 7일
latency-range-quarter = 90일
latency-average = 평균
latency-min = 최소
latency-max = 최대
latency-jitter = 지터
latency-moved = { $name }의 주소가 { $new }(으)로 변경되었지만 아직 { $old }을(를) 모니터링하고 있습니다. 대상을 편집하고 저장하면 업데이트됩니다.
latency-alert-loss = { $name }에서 { $target }(으)로의 손실이 5분 동안 { $limit }%를 초과했습니다
latency-alert-delay = { $name }에서 { $target }(으)로의 지연 시간이 5분 동안 { $limit } ms를 초과했습니다
activity-latency-loss-raised = { $name }에서 { $target }(으)로의 손실이 한도를 초과했습니다
activity-latency-loss-cleared = { $name }에서 { $target }(으)로의 손실이 정상으로 돌아왔습니다
activity-latency-delay-raised = { $name }에서 { $target }(으)로의 지연 시간이 한도를 초과했습니다
activity-latency-delay-cleared = { $name }에서 { $target }(으)로의 지연 시간이 정상으로 돌아왔습니다
latency-form-add = 대상 추가
ui-latency-edit = 편집…
latency-form-edit = 대상 편집
latency-form-start = 출발지 { $name }
latency-form-choose = 호스트를 선택하거나 주소 입력
latency-form-type = 주소 입력
latency-form-type-open = 주소 입력…
latency-form-address = 주소
latency-form-name = 이름
latency-form-optional = 선택 사항
latency-form-method = 방식
latency-form-port = 포트
latency-form-alerts = 경고
latency-form-loss = 손실 초과
latency-form-delay = 지연 시간 초과
latency-form-note = 5분 동안 지속되면 경고하며, Rokan이 { $name }에 연결되어 있을 때만 작동합니다.
latency-form-ssh = 포트 { $port }은(는) { $name }의 SSH 포트입니다. 프로브할 때마다(15초마다) SSH 로그에 기록이 남습니다.
latency-form-address-changed = 주소가 변경되었습니다. 저장하면 기록이 새로 시작되고 기존 기록은 삭제됩니다.
latency-form-method-changed = 방식이 변경되었습니다. 저장하면 기록이 새로 시작되고 기존 기록은 삭제됩니다.
latency-form-port-changed = 포트가 변경되었습니다. 저장하면 기록이 새로 시작되고 기존 기록은 삭제됩니다.
latency-form-invalid-address = 유효한 IP 주소 또는 도메인 이름을 입력하세요
latency-form-invalid-loss = 손실은 1–100이어야 합니다
latency-form-invalid-delay = 지연 시간을 입력하세요
latency-form-duplicate = 이 대상은 이미 모니터링 중입니다
latency-conflict = 대상이 다른 곳에서 변경되어 이 변경 사항이 저장되지 않았습니다.
latency-delete-title = 대상 { $name }을(를) 삭제할까요?
latency-delete-text = 모니터링을 중지하고 이 대상의 전체 기록을 삭제합니다. 이 작업은 되돌릴 수 없습니다.
latency-matrix-note = 최근 1시간 평균 지연 시간 · 행은 출발지, 열은 도착지
latency-matrix-hidden = 표시 안 됨 { $count } · 연결 안 됨, 모니터링 없음
latency-matrix-start = 출발지
latency-matrix-loss = 손실 { $value }
latency-matrix-add = 추가
latency-matrix-offline = 연결되지 않아 이 호스트를 출발지로 하는 데이터를 읽을 수 없습니다
latency-matrix-no-agent = 에이전트가 설치되지 않아 출발지로 사용할 수 없습니다
latency-matrix-empty = 모니터링이 없습니다.
latency-matrix-empty-hint = 셀에서 하나씩 추가하거나 목록에서 여러 호스트를 선택해 상호 모니터링하세요.
latency-cell-hour = 최근 1시간 평균
latency-cell-day = 최근 24시간
latency-mutual-title = 서로 지연 시간을 모니터링할까요(호스트 { $count })?
latency-mutual-summary = 방향 { $all }: 추가 { $new } · 기존 { $old }.
latency-mutual-summary-skipped = 방향 { $all }: 추가 { $new } · 기존 { $old } · 건너뜀 { $skipped }.
latency-mutual-note = 각 출발지 호스트에 다른 호스트의 주소가 저장됩니다. 추가되는 대상은 ICMP를 사용하며 손실이 { $limit }%를 초과하면 경고합니다.
latency-mutual-new = 추가
latency-mutual-present = 기존
latency-mutual-skipped = 건너뜀
latency-mutual-failed = 실패
latency-mutual-no-agent = { $name }에 에이전트가 설치되지 않아 출발지로 사용할 수 없습니다.
latency-mutual-old-agent = { $name }의 에이전트 버전이 오래되어 출발지로 사용할 수 없습니다.
latency-mutual-offline = { $name }이(가) 연결되지 않아 출발지로 사용할 수 없습니다.
latency-mutual-full = { $name }의 대상 수가 한도({ $max })에 도달했습니다.
latency-mutual-failure = { $name }: { $reason }
latency-mutual-reading = 모니터링 대상을 읽는 중…
latency-mutual-done = 추가된 대상: { $count }
latency-source-local = 이 컴퓨터에서 이 호스트까지
latency-source-targets = 모니터링 대상
ui-host-action-monitor-latency = 서로 지연 시간 모니터링…

tunnel-target-self = 이 호스트의 포트
tunnel-target-address = 다른 주소
tunnel-target-host = 다른 호스트
tunnel-label-port = { $name }의 포트
tunnel-label-service = { $name }의 서비스
tunnel-label-service-unknown = 대상 호스트의 서비스
tunnel-label-via = 경유
tunnel-label-transport = 전송 방식
tunnel-label-way = 연결 방향
tunnel-no-agent = 에이전트가 설치되지 않음
tunnel-connect-hint = 연결하면 서비스를 선택할 수 있습니다
tunnel-not-linux = { $host }은(는) Linux 호스트가 아니므로 터널을 사용할 수 없습니다
tunnel-reading = 호스트 상태를 읽는 중…
tunnel-all-addresses = 모든 주소
tunnel-via-tls = TLS 직접 연결
tunnel-via-tls-note = 에이전트가 전송하므로 패키지를 설치할 필요가 없습니다. 127.0.0.1에서만 수신하는 서비스에도 접근할 수 있습니다.
tunnel-via-wireguard-note = 시스템 커널이 전송하며 wireguard-tools를 설치해야 합니다. 서비스가 모든 주소에서 수신해야 합니다.
tunnel-via-plain = 암호화 안 함
tunnel-via-plain-note = 터널 없이 대상 호스트의 공인 주소로 바로 전달합니다. 서비스가 해당 주소에서 수신해야 합니다.
tunnel-plain-refused = 사용할 수 없음: { $reason }
tunnel-plain-bound = { $service }이(가) { $address }에서만 수신합니다. 공인 주소에서 수신해야 합니다
tunnel-wireguard-bound = { $service }이(가) { $address }에서만 수신합니다. 모든 주소에서 수신해야 합니다
tunnel-wireguard-kernel = { $name }의 커널이 WireGuard를 지원하지 않습니다
tunnel-wireguard-foreign = { $name }의 인터페이스 rokan0은 Rokan이 관리하지 않습니다
tunnel-wireguard-lost = { $name }의 WireGuard 키가 없거나 손상되었습니다
tunnel-wireguard-installer = { $name }에 wireguard-tools가 없으며 apt, dnf, pacman도 없습니다
tunnel-wireguard-addresses = 10.86.0.0부터 10.95.255.255까지 사용 가능한 터널 주소가 없습니다
tunnel-wireguard-network = { $name }의 네트워크 { $network }에 터널 주소 { $address }이(가) 포함되어 있습니다
tunnel-plain-ipv6 = ufw는 IPv6 주소로의 전달을 지원하지 않습니다
tunnel-plain-note = 두 호스트 사이의 내용이 암호화되는지는 서비스 자체에 달려 있습니다. { $name }의 방화벽에서 { $source }발 { $port }을(를) 허용해야 합니다.
tunnel-plain-note-any = 두 호스트 사이의 내용이 암호화되는지는 서비스 자체에 달려 있습니다. { $name }의 방화벽에서 { $port }을(를) 허용해야 합니다.
tunnel-installs-both = 두 호스트에 wireguard-tools를 설치합니다.
tunnel-installs-one = { $name }에 wireguard-tools를 설치합니다.
tunnel-notes = { $first } { $then }
tunnel-udp-quic = UDP는 QUIC만 지원
tunnel-udp-over-tcp = 두 호스트 사이의 터널이 TCP를 사용하므로 UDP를 지원하지 않습니다.
tunnel-standing = { $entry }와(과) { $target } 사이에 이미 터널이 있습니다.
tunnel-way = { $from }에서 { $to }(으)로 연결
tunnel-way-auto = 자동: { $way }
tunnel-no-public = { $name }에 공인 주소가 없습니다
tunnel-behind-jump = { $name }은(는) 점프 호스트 또는 프록시를 거쳐 연결됩니다
tunnel-unresolved = { $from }에서 { $name }의 주소를 확인할 수 없습니다
tunnel-same-host = 입구와 같은 호스트입니다.
tunnel-source-invalid = 올바른 주소 또는 네트워크가 아닙니다
tunnel-port-forwarded = 다른 포트 포워딩에서 사용 중
tunnel-page-gone = 이 호스트의 방화벽 페이지가 준비되지 않았습니다. 새로 고친 후 다시 시도하세요.
tunnel-side-entry = { $name } 입구
tunnel-side-target = { $name } 대상 호스트
tunnel-term-open = 허용할 포트
tunnel-term-dial = 연결 대상
tunnel-term-allow = 접근 허용
tunnel-term-interface = 추가 인터페이스
tunnel-only = { $name }만
tunnel-service-note = 에이전트가 제공하며 일반 사용자로 실행됩니다
tunnel-source-translated = { $name }의 발신 주소를 확인할 수 없어 출발지를 제한할 수 없습니다. 다른 호스트의 연결은 거부됩니다.
tunnel-source-moving = { $name }의 주소가 고정되어 있지 않아 출발지를 제한할 수 없습니다. 다른 호스트의 연결은 거부됩니다.
tunnel-confirm-footer = 적용 후 SSH 연결을 자동으로 확인하고 연결할 수 없으면 되돌립니다
tunnel-step-check = 두 호스트 확인
tunnel-step-setup = { $name } 설정
tunnel-step-wait = 터널 연결 대기
tunnel-step-undo = 변경 되돌리기
tunnel-port-open = { $port }이(가) 이미 허용되어 있습니다.
tunnel-port-proving = { $port }을(를) 허용했습니다. SSH 연결을 확인하는 중입니다.
tunnel-port-proved = { $port }을(를) 허용했습니다. SSH 연결이 정상입니다.
tunnel-countdown = { $seconds }초 남았습니다. 확인하지 못하면 자동으로 되돌립니다.
tunnel-service-started = TLS 직접 연결 서비스를 시작했습니다.
tunnel-installing = { $name }에 wireguard-tools를 설치하는 중입니다.
tunnel-install-failed = wireguard-tools를 설치하지 못했습니다: { $reason }
tunnel-install-failed-on = { $name }에 wireguard-tools를 설치하지 못했습니다: { $reason }
tunnel-install-other = 패키지 관리자가 오류를 보고했습니다.
tunnel-slow = { $seconds }초 동안 기다렸지만 { $from }이(가) { $to }에 연결되지 않았습니다.
tunnel-slow-hint = { $name }이(가) 있는 클라우드 제공업체의 보안 그룹을 확인하세요. 다음을 허용해야 합니다.
tunnel-keep-waiting = 계속 기다리기
tunnel-cancel = 취소하고 되돌리기
talk-cancelled = 취소됨
tunnel-failed = 추가하지 못했습니다.
tunnel-failed-restored = 추가하지 못했습니다. 두 호스트를 모두 되돌렸습니다.
tunnel-reapplied = 포트 포워딩을 다시 적용했습니다.
tunnel-done = 포트 포워딩을 추가했습니다.
tunnel-left = { $name }을(를) 되돌리지 못했습니다. 남은 항목: { $what }.
talk-no-connection = { $name }의 관리 연결을 사용할 수 없습니다.
talk-timeout = { $name }에서 작업 시간이 초과되었습니다.
tunnel-kept-unknown = { $name }의 설정이 삭제되었는지 확인하지 못했습니다.
tunnel-left-unknown = { $name }이(가) 복원되었는지 확인하지 못했습니다.
tunnel-left-used = { $name }에 { $what }이(가) 남아 있습니다. 다른 설정에서 사용 중입니다.
tunnel-rule-asleep = { $name }의 방화벽이 실행 중이 아닙니다. { $port } 허용 규칙은 남아 있으며 방화벽이 시작되면 다시 적용됩니다.
tunnel-forward-asleep = { $name }의 방화벽이 실행 중이 아닙니다. 포트 포워딩 { $port }은(는) 남아 있으며 방화벽이 시작되면 다시 적용됩니다.
tunnel-left-rule = 방화벽 규칙 { $port }
tunnel-left-forward = 포트 포워딩 { $port }
tunnel-left-tunnel = { $name }(으)로의 터널
tunnel-changed = 호스트 상태가 변경되어 작업을 중단했습니다.
talk-lost = { $name }와(과)의 연결이 끊어졌고 30초 안에 복구되지 않았습니다.
tunnel-reverted = 방화벽 변경 후 { $name }에 새 SSH 연결을 설정하지 못해 변경을 되돌렸습니다.
talk-busy = { $name }의 에이전트가 다른 변경을 처리하고 있습니다.
tunnel-not-applied = { $name }의 터널 설정이 적용되지 않았습니다.
tunnel-relaunch = 두 호스트의 포트 포워딩을 변경하는 중입니다. 다시 시작하면 변경이 중단됩니다.
tray-tunnels-count = 변경 중인 포트 포워딩: { $n }
tunnel-label-active = 현재 연결
tunnel-label-received = 수신량
tunnel-label-sent = 송신량
tunnel-label-entry = 입구
tunnel-label-exit = 대상 서비스
tunnel-label-incoming = 다른 호스트에서
tunnel-label-last = 마지막 연결
tunnel-label-tunnel = 터널
tunnel-label-tunnel-port = 터널 포트
tunnel-from = { $name }에서
tunnel-full = 한도 도달
tunnel-gone = { $name }에 이 호스트와의 터널이 더 이상 없습니다.
tunnel-gone-forward = { $name }에 { $service }(으)로의 포트 포워딩이 더 이상 없습니다.
tunnel-idle = { $name }와의 터널을 사용하는 포트 포워딩이 없습니다.
tunnel-remains = 이 호스트에 TLS 직접 연결 서비스와 { $port } 허용 규칙이 남아 있습니다.
tunnel-remains-service = 이 호스트에 TLS 직접 연결 서비스가 남아 있습니다.
tunnel-remains-rule = 이 호스트에 해당 접근 허용이 남아 있습니다.
tunnel-remains-interface = 이 호스트에 인터페이스 rokan0이 남아 있습니다.
tunnel-remains-interface-port = 이 호스트에 인터페이스 rokan0과 { $port } 허용 규칙이 남아 있습니다.
tunnel-differs = 양쪽 설정이 일치하지 않습니다.
tunnel-differs-transport = { $entry }은(는) { $here }, { $target }은(는) { $there }을(를) 사용합니다.
tunnel-differs-both = { $entry }와 { $target } 모두 상대에게 연결하도록 설정되어 있습니다.
tunnel-differs-neither = { $entry }와 { $target } 모두 상대의 연결을 기다리도록 설정되어 있습니다.
tunnel-differs-missing = { $entry }은(는) { $here }(으)로 전달하지만 { $target }에 해당 설정이 없습니다.
tunnel-differs-service = { $entry }은(는) { $here }(으)로 전달하고 { $target }은(는) { $there }을(를) 허용합니다.
tunnel-differs-forward = { $name }의 방화벽에 { $target }(으)로 가는 포트 포워딩이 없습니다.
tunnel-connecting = 터널에 연결 중입니다.
tunnel-dropped = 터널이 { $time }에 끊어져 다시 연결 중입니다.
tunnel-dropped-note = 복구될 때까지 이 포트로의 새 연결은 실패합니다.
tunnel-unreachable = 대상 호스트에 연결할 수 없습니다.
tunnel-unreachable-in = { $time }부터 { $name }의 연결이 없습니다. 해당 호스트가 온라인인지, { $to }의 { $port }에 접근할 수 있는지 확인하세요.
tunnel-unreachable-out = { $time }부터 { $to }에 연결할 수 없습니다. 해당 호스트가 온라인인지, 이 호스트에서 { $port }에 접근할 수 있는지 확인하세요.
tunnel-state-connecting = 연결 중
tunnel-state-differs = 설정 불일치
tunnel-state-down = 터널 미실행
tunnel-state-listen = 터널 포트 사용 중
tunnel-state-port = 포트 사용 중
tunnel-state-refused = 연결 거부됨
tunnel-state-service = 서비스 응답 없음
tunnel-state-unknown = 상태 알 수 없음
tunnel-state-unreachable = 대상 호스트 연결 불가
tunnel-state-unreachable-entry = 입구 호스트 연결 불가
tunnel-silent = { $name }의 터널 서비스가 응답하지 않습니다.
tunnel-silent-note = 터널 상태를 읽을 수 없습니다. rokan-tunnel 서비스가 실행 중인지 확인하세요.
tunnel-down = 터널이 실행 중이 아닙니다.
tunnel-down-note = { $name }의 인터페이스 rokan0이 실행 중이 아닙니다.
tunnel-absent-note = { $name }의 인터페이스 rokan0에 이 터널이 없습니다.
tunnel-show-service = 서비스 보기
tunnel-no-service = 대상 서비스가 응답하지 않습니다.
tunnel-no-service-note = { $name }의 { $place }이(가) 연결을 거부합니다. { $service }이(가) 실행 중인지 확인하세요.
tunnel-no-service-unnamed = { $name }의 { $place }이(가) 연결을 거부합니다. 서비스가 실행 중인지 확인하세요.
tunnel-port-taken = { $name }의 { $port }을(를) 다른 프로그램이 사용 중입니다.
tunnel-port-taken-note = 포트가 비면 자동으로 복구됩니다.
tunnel-state-deaf = 터널 포트 사용 불가
tunnel-port-refused = 방화벽 규칙이 { $port }을(를) 거부합니다: { $rule }. 먼저 해당 규칙을 변경하세요.
tunnel-port-failed = { $name }이(가) { $port }에서 수신 대기할 수 없습니다.
tunnel-listen-note = 이 호스트는 현재 터널 연결을 받을 수 없습니다. 자동으로 다시 시도합니다.
tunnel-refused = { $from }에서 { $to }(으)로의 터널 연결이 거부되었습니다.
tunnel-refused-note = 두 호스트에 저장된 키가 일치하지 않습니다. 이 포트 포워딩을 삭제한 후 다시 추가하세요.
tunnel-reapply = 포트 포워딩 다시 적용
tunnel-reapply-button = 다시 적용…
tunnel-reapply-now = 다시 적용
tunnel-reapply-failed = 다시 적용하지 못했습니다.
tunnel-reapply-restored = 다시 적용하지 못했습니다. 두 호스트 모두 복원되었습니다.
tunnel-settled = 호스트 설정이 변경되어 다시 적용할 필요가 없습니다.
tunnel-unchanged = 변경 없음
tunnel-was = 이전: { $value }
tunnel-delete = 이 포트 포워딩을 삭제할까요?
tunnel-delete-active = { $entry }:{ $port }이(가) 더 이상 { $target }(으)로 전달되지 않습니다. 끊어질 연결: { $count }
tunnel-delete-idle = { $entry }:{ $port }이(가) 더 이상 { $target }(으)로 전달되지 않습니다.
tunnel-delete-exit = { $entry }이(가) 더 이상 { $target }의 { $service }에 접근할 수 없습니다.
tunnel-delete-offline = { $name }이(가) 연결되지 않아 함께 삭제할 수 없습니다. 해당 호스트의 터널 설정은 유지되며 다음 연결 시 삭제할 수 있습니다.
tunnel-delete-unread = { $name }의 터널 설정을 읽을 수 없어 함께 삭제할 수 없습니다. 설정은 유지되며 읽을 수 있게 되면 삭제할 수 있습니다.
tunnel-delete-reason = { $reason }. 지금은 { $name }의 부분만 삭제할 수 있습니다.
tunnel-delete-part = { $name }의 부분만 삭제할까요?
tunnel-delete-tunnel = { $name }와의 터널을 삭제할까요?
tunnel-delete-too = { $name }와의 터널도 삭제
tunnel-delete-here = 이 부분만 삭제
tunnel-delete-failed = 삭제하지 못했습니다.
tunnel-deleted = 포트 포워딩이 삭제되었습니다.
tunnel-kept = { $name }에서 삭제하지 못한 항목: { $what }.
tunnel-step-delete = { $name }의 설정 삭제
tunnel-unused = 이 터널을 사용하는 다른 포워딩이 없습니다. { $then }
tunnel-removes-both = 두 호스트의 TLS 직접 연결 서비스와 { $port } 허용 규칙도 함께 제거됩니다.
tunnel-removes-services = 두 호스트의 TLS 직접 연결 서비스도 함께 제거됩니다.
tunnel-removes-here = { $name }의 TLS 직접 연결 서비스와 { $port } 허용 규칙도 함께 제거됩니다.
tunnel-removes-service = { $name }의 TLS 직접 연결 서비스도 함께 제거됩니다.
tunnel-removes-shared = 다른 터널에 필요한 TLS 직접 연결 서비스와 허용 규칙은 유지됩니다.
tunnel-removes-both-interfaces = 두 호스트의 인터페이스 rokan0과 { $port } 허용 규칙도 함께 제거됩니다.
tunnel-removes-interfaces = 두 호스트의 인터페이스 rokan0도 함께 제거됩니다.
tunnel-removes-interface-here = { $name }의 인터페이스 rokan0과 { $port } 허용 규칙도 함께 제거됩니다.
tunnel-removes-interface = { $name }의 인터페이스 rokan0도 함께 제거됩니다.
tunnel-removes-shared-interface = 다른 터널에 필요한 인터페이스 rokan0과 허용 규칙은 유지됩니다.
tunnel-others-reverted = { $name }의 방화벽 변경과 그동안의 다른 변경을 복원했습니다.
agent-uninstall-forwards = 다음 포트 포워딩이 중단됩니다
agent-uninstall-keeps = 다음 포트 포워딩은 유지됩니다
agent-uninstall-forwards-unknown = 포트 포워딩 목록을 읽을 수 없습니다. TLS 직접 연결을 통한 포트 포워딩이 있으면 중단됩니다.
agent-uninstall-ports = 방화벽은 { $ports }을(를) 계속 허용합니다. 더 이상 필요하지 않은 규칙은 방화벽에서 직접 삭제해야 합니다.
topology-entries = 입구 { $count }
topology-targets = 대상 { $count }
topology-unsaved = 저장되지 않음
topology-gone = 상대 쪽에서 삭제됨
topology-offline = 연결 안 됨 { $count }
topology-unread = 읽을 수 없음 { $count }
topology-hidden = 해당 포워딩이 표시되지 않을 수 있음
topology-direction = 화살표는 입구에서 대상으로 향함
topology-idle = 포워딩 없음
topology-empty = 호스트 간 포워딩 없음
topology-empty-hint = 호스트 오른쪽의 점을 다른 호스트로 드래그하면 포트 포워딩이 추가됩니다.
topology-drag = 다른 호스트로 드래그하여 포워딩 추가
topology-add = 포워딩 추가: { $entry } → { $target }
topology-spoken = { $entry }에서 { $target }(으)로 포워딩
topology-spoken-both = { $entry }와(과) { $target } 상호 포워딩

ui-nav-costs = 비용
ui-settings-costs = 비용
ui-costs-reminder = 첫 알림
ui-costs-reminder-hint =
    { $n ->
        [0] 만료 전에 알림을 보내지 않습니다
        [3] 이후 만료 1일 전, 당일에 다시 알립니다
        [7] 이후 만료 1일 전, 당일에 다시 알립니다
       *[other] 이후 만료 7일 전, 1일 전, 당일에 다시 알립니다
    }
ui-costs-lookup = 만료일 자동 조회
ui-costs-lookup-hint = 7일마다 레지스트리에 조회하고, 만료가 가까워지면 매일 조회합니다. 도메인은 해당 레지스트리로 전송되며, 일부 레지스트리의 조회는 암호화되지 않습니다
ui-costs-currency = 환산 통화
ui-costs-currency-hint = 유럽중앙은행이 영업일마다 공표하는 참고 환율을 사용하며, 추정용입니다
ui-costs-filter = 비용 필터링
ui-costs-todo = 처리 필요
ui-costs-todo-count = 처리 필요 { $n }
ui-costs-add-host = 호스트…
ui-costs-add-domains = 도메인…
ui-costs-add-cost = 비용 추가
ui-costs-first-host = 호스트 추가
ui-costs-first-domain = 도메인 추가
ui-costs-look-up = 지금 조회
ui-costs-look-up-all = 모든 도메인의 만료일 조회
ui-costs-renewed = 갱신함
ui-costs-renew = 갱신함…
ui-costs-edit = 편집…
ui-costs-delete = 삭제…
ui-costs-more = 추가 작업
ui-costs-other-currency = 기타 통화…
ui-costs-failed = 비용 기록을 읽을 수 없음
ui-costs-no-hosts = 연결된 호스트 없음
ui-costs-no-notes = 메모 없음
ui-costs-registry = 레지스트리
ui-costs-pick-hosts = 호스트 선택(선택 사항)
ui-costs-pick-hosts-hint = 한 주문에 여러 대가 포함되어 있으면 여러 호스트를 연결할 수 있습니다
ui-costs-due = 만료일
ui-costs-new-due = 새 만료일
ui-costs-source = 만료일 출처
ui-costs-by-hand = 직접 입력
ui-costs-auto-renew = 자동 갱신
ui-costs-on = 켬
ui-costs-off = 끔
ui-costs-optional = 선택 사항
ui-costs-vendors = 사용한 업체
ui-costs-price-currency = 통화
ui-costs-cycle = 결제 주기
ui-costs-cycle-month = 매월
ui-costs-cycle-quarter = 분기마다
ui-costs-cycle-half-year = 반년마다
ui-costs-cycle-year = 매년
ui-costs-cycle-two-years = 2년마다
ui-costs-cycle-three-years = 3년마다
ui-costs-cycle-custom = 사용자 지정
ui-costs-cycle-once = 일회성
ui-costs-cycle-usage = 종량제
ui-costs-every = 매
ui-costs-unit = 단위
ui-costs-unit-day = 일
ui-costs-unit-month = 개월
ui-costs-unit-year = 년
ui-costs-domains-hint = 한 줄에 하나씩, 하위 도메인 제외
ui-costs-results = 조회 결과
ui-costs-domains-note = 가격, 갱신 방식, 업체는 위의 모든 도메인에 적용되며, 추가한 후 각각 변경할 수 있습니다
ui-costs-reminders = 알림
ui-costs-reminders-hint = Rokan이 실행 중이고 잠겨 있지 않을 때만 전송됩니다. 놓친 알림은 다음에 열 때 전송됩니다
ui-costs-totals = 합계
ui-date-placeholder = 년-월-일
ui-date-calendar = 달력 열기
ui-date-previous-month = 이전 달
ui-date-next-month = 다음 달
ui-costs-reminder-days = { $n }일 전
hosts-column-expires = 만료
costs-all = 전체 비용
costs-of-hosts = 호스트 비용
costs-of-domains = 도메인 비용
costs-unrecorded = 기록되지 않은 호스트
costs-undated = 만료일 미입력
costs-scope-all = 전체
costs-scope-hosts = 호스트
costs-scope-domains = 도메인
costs-scope-vendors = 업체
costs-scope-missing = 보완 필요
costs-yearly = 연간
costs-monthly = 월평균
costs-soon = 향후 30일 내 만료
costs-expired-included = 만료됨 { $count } 포함
costs-rates = 환율 { $date } · 유럽중앙은행 참고 환율, 추정용
costs-rates-stale = 환율 { $date }, 현재 업데이트할 수 없음
costs-own-currencies = 원래 통화로 표시
costs-skipped = 제외됨: { $items }
costs-unpriced = 가격 미입력 { $count }
costs-once-count = 일회성 { $count }
costs-unrated = { $amount } (환율 없음)
costs-currency = { $currency }(으)로 환산
costs-currency-none = 환산 안 함
costs-column-name = 이름
costs-column-vendor = 업체
costs-column-price = 갱신 가격
costs-column-monthly = 월 환산
costs-column-due = 만료
costs-column-left = 남은 기간
costs-column-renewal = 갱신
costs-section-expired = 만료됨
costs-section-soon = 30일 이내
costs-section-later = 이후
costs-section-none = 만료일 없음
costs-hosts-count = 호스트 { $count }
costs-unset = 미입력
costs-once = 일회성
costs-usage = 종량제
costs-auto = 자동
costs-manual = 수동
costs-days = { $count }일
costs-today = 오늘 만료
costs-overdue = { $count }일 지남
costs-price-month = { $price } / 월
costs-price-quarter = { $price } / 분기
costs-price-half-year = { $price } / 반년
costs-price-year = { $price } / 년
costs-price-days = { $price } / { $count }일
costs-price-months = { $price } / { $count }개월
costs-price-years = { $price } / { $count }년
costs-price-usage = 약 { $price } / 월
costs-renewal = 갱신 방식
costs-renewal-auto = 자동 갱신
costs-renewal-manual = 수동 갱신
costs-converted-title = 환산
costs-converted = { $month } / 월 · { $year } / 년
costs-registry-expires = 만료일
costs-registrar = 등록 대행자
costs-status = 상태
costs-looked = 마지막 조회
costs-unpublished = 비공개
costs-phase-active = 정상
costs-phase-auto-renewed = 자동 갱신 유예 기간
costs-phase-redemption = 복구 유예 기간
costs-phase-pending-delete = 삭제 대기
costs-unregistered = 미등록
costs-unpublished-note = 레지스트리가 만료일을 공개하지 않습니다. 직접 입력하고 갱신 후 수정하십시오.
costs-unconfirmed = 갱신 여부가 확인되지 않았습니다.
costs-unconfirmed-note = 레지스트리가 { $date }까지 자동 연장했습니다. 결제하지 않으면 회수될 수 있습니다
costs-redemption = 도메인이 복구 유예 기간에 있으며 곧 삭제됩니다.
costs-redemption-note = 복구 가능 여부와 비용은 등록 대행자에게 문의하십시오
costs-pinned-note = 만료일은 직접 입력한 값입니다. 레지스트리의 만료일은 { $date }입니다.
costs-not-found = 레지스트리에 이 도메인이 없습니다. 철자를 확인하십시오.
costs-not-found-note = 하위 도메인을 제외한 등록된 도메인 입력
costs-offline = 레지스트리에 연결할 수 없습니다. 나중에 자동으로 다시 시도합니다.
costs-offline-once = 레지스트리에 연결할 수 없습니다.
costs-offline-note = 마지막 성공 조회: { $time }
costs-limited = 조회가 너무 잦습니다. { $time } 이후에 다시 시도합니다.
costs-limited-once = 조회가 너무 잦습니다. 나중에 다시 시도하세요.
costs-refused = 레지스트리가 조회를 거부합니다. 직접 입력하고 갱신 후 수정하십시오.
costs-unreadable = 레지스트리의 응답을 인식할 수 없습니다. 직접 입력하십시오.
costs-unsupported = 이 접미사의 조회 서비스가 없습니다. 직접 입력하고 갱신 후 수정하십시오.
costs-empty = 비용 기록 없음
costs-empty-note = 호스트와 도메인의 갱신 가격과 만료일을 기록하면 만료 전에 알림을 보냅니다.
costs-no-match = 일치하는 비용 없음
costs-all-recorded = 모든 호스트에 비용 기록이 있습니다
costs-read-failed = 보관함을 읽지 못했습니다. 기록은 변경되지 않았습니다.
costs-delete = “{ $name }”의 비용 기록을 삭제할까요?
costs-delete-host = 가격, 만료일, 메모를 삭제하고 알림을 중지합니다. 연결된 호스트에는 영향을 주지 않습니다.
costs-delete-domain = 가격, 만료일, 메모를 삭제하고 알림과 조회를 중지합니다. 도메인 자체에는 영향을 주지 않습니다.
costs-host-none = 기록 없음
costs-host-shared = { $name } · 공유 호스트 { $count }
costs-notice-ahead = { $count }일 후 만료({ $date })
costs-notice-tomorrow = 내일 만료({ $date })
costs-notice-price = { $text }, 갱신 { $price }
costs-notice-today = 오늘 만료, 아직 갱신되지 않음
costs-notice-overdue = { $count }일 지남, 아직 갱신되지 않음
costs-notice-auto =
    { $count ->
        [0] 오늘 자동 갱신({ $date })
       *[other] { $count }일 후 자동 갱신({ $date })
    }
costs-notice-auto-price = { $text }, { $price }
costs-notice-many = 곧 만료 { $count }
costs-notice-names = { $names } 등 { $count }
costs-form-host = 호스트 비용 추가
costs-form-domains = 도메인 추가
costs-form-edit = “{ $name }” 편집
costs-form-renew = “{ $name }”을(를) 갱신됨으로 표시
costs-form-add-count = 추가 { $count }
costs-form-estimate = 월 예상 금액
costs-form-yearly = 환산 { $price } / 년
costs-form-vendor-hint = 기본값은 등록 대행자
costs-form-lookup-note = 조회할 때 도메인이 해당 레지스트리로 전송되며, 일부 레지스트리의 조회는 암호화되지 않습니다. 자동 조회는 “설정 · 비용”에서 끌 수 있습니다.
costs-form-manual-note = 레지스트리의 만료일은 { $date }입니다. 직접 입력하면 더 이상 자동으로 업데이트되지 않습니다.
costs-form-renew-price = 갱신 가격({ $currency })
costs-form-renew-note = 기존 만료일 { $date }, 주기 { $cycle }. 가격이 바뀐 경우 여기에서 수정하십시오. 이후에는 새 가격으로 계산합니다.
costs-form-no-name = 이름을 입력하십시오
costs-form-long-name = 이름이 너무 깁니다
costs-form-invalid-amount = 올바른 금액을 입력하십시오
costs-form-large-amount = 금액이 너무 큽니다
costs-form-precise-amount = { $currency }의 소수점 이하는 최대 { $count }자리입니다
costs-form-invalid-every = 1–{ $max } 범위여야 합니다
costs-form-invalid-date = 올바른 날짜를 입력하십시오(예: 2027-01-01)
costs-form-long-notes = 메모가 너무 깁니다
costs-form-no-domains = 도메인을 하나 이상 입력하십시오
costs-form-many-domains = 한 번에 최대 { $max }개의 도메인을 추가할 수 있습니다. 나머지는 표시되지 않습니다
costs-result-asking = 조회 중
costs-result-waiting = 조회 대기 중
costs-result-not-asked = 조회 안 함
costs-result-unpublished = 레지스트리가 만료일을 공개하지 않습니다
costs-result-refused = 레지스트리가 조회를 거부합니다
costs-result-unsupported = 이 접미사의 조회 서비스가 없습니다
costs-result-failed = 조회하지 못했습니다. 나중에 자동으로 다시 시도합니다
costs-result-unreadable = 레지스트리의 응답을 인식할 수 없습니다
costs-result-not-found = 레지스트리에 이 도메인이 없습니다. 등록된 도메인을 입력하십시오
costs-result-recorded = 이미 비용 기록이 있어 추가하지 않습니다
costs-result-invalid = 올바른 도메인이 아닙니다
currency-cny = 중국 위안
currency-usd = 미국 달러
currency-eur = 유로
currency-gbp = 영국 파운드
currency-jpy = 일본 엔
currency-hkd = 홍콩 달러
currency-twd = 신 타이완 달러
currency-krw = 대한민국 원
currency-sgd = 싱가포르 달러
currency-rub = 러시아 루블
currency-aud = 호주 달러
currency-cad = 캐나다 달러
currency-nzd = 뉴질랜드 달러
currency-chf = 스위스 프랑
currency-sek = 스웨덴 크로나
currency-nok = 노르웨이 크로네
currency-dkk = 덴마크 크로네
currency-isk = 아이슬란드 크로나
currency-pln = 폴란드 즈워티
currency-czk = 체코 코루나
currency-huf = 헝가리 포린트
currency-ron = 루마니아 레우
currency-uah = 우크라이나 흐리우냐
currency-kzt = 카자흐스탄 텡게
currency-try = 튀르키예 리라
currency-ils = 이스라엘 신 셰켈
currency-aed = 아랍에미리트 디르함
currency-inr = 인도 루피
currency-idr = 인도네시아 루피아
currency-myr = 말레이시아 링깃
currency-php = 필리핀 페소
currency-thb = 태국 밧
currency-vnd = 베트남 동
currency-brl = 브라질 레알
currency-mxn = 멕시코 페소
currency-zar = 남아프리카 공화국 랜드
win-setup-key-mismatch = 호스트 키가 연결 정보와 일치하지 않아 연결을 중단했습니다. 호스트에서 명령을 다시 실행한 다음 새 연결 정보를 붙여넣으세요.
win-setup-entry = Windows 호스트 추가…
win-setup-title = Windows 호스트 추가
win-setup-step-open = Windows 컴퓨터에서 관리자 권한으로 PowerShell 열기
win-setup-step-open-note = 시작 단추를 마우스 오른쪽 단추로 클릭하고 “Windows PowerShell(관리자)” 또는 “터미널(관리자)” 선택
win-setup-step-run = 다음 명령 실행
win-setup-run-note = 보통 2~5분 소요, 한 번만 실행
win-setup-does-install = OpenSSH 서버를 설치하고 시작. SSH 키 로그인만 허용하며 비밀번호 로그인은 사용하지 않음
win-setup-does-keep = 기존 OpenSSH 서버는 설정을 유지하고 이 Rokan의 공개 키만 추가
win-setup-source = 연결을 허용할 범위
win-setup-source-lan = 로컬 네트워크
win-setup-source-tailscale = 로컬 네트워크 및 Tailscale
win-setup-source-any = 모든 주소
win-setup-any-warning = “모든 주소”를 선택하면 이 호스트에 접근할 수 있는 모든 기기가 연결을 시도할 수 있습니다. Rokan이 설정한 서버는 계속 SSH 키로만 로그인할 수 있습니다.
win-setup-step-paste = 명령 마지막에 표시된 연결 정보 붙여넣기
win-setup-paste-hint = 호스트 키 지문이 포함되며 첫 연결 시 자동으로 확인
win-setup-placeholder = 사용자 이름@주소:포트 지문
win-setup-agent = 연결 후 에이전트 설치
win-setup-agent-note = 시스템 권한으로 실행되며 모니터링과 데스크톱 미리보기에 사용
win-setup-incomplete = 연결 정보가 완전하지 않습니다. 명령 마지막에 표시된 줄 전체를 붙여넣으세요.
win-setup-unreachable = { $address }에 연결할 수 없습니다. 두 기기가 같은 로컬 네트워크에 있고 호스트가 절전 상태가 아닌지 확인하세요.
win-setup-connecting = 연결 중…
win-setup-key-name = Windows 호스트(미사용)
win-agent-absent = 에이전트를 설치하면 모니터링, 프로세스, 데스크톱 미리보기를 볼 수 있습니다.
win-agent-root-note = 에이전트는 시스템 권한으로 실행됩니다.
win-agent-admin = 에이전트를 설치하려면 관리자 계정이 필요합니다.
win-agent-admin-note = 현재 계정 { $user }은(는) 관리자가 아닙니다. 터미널과 파일은 계속 사용할 수 있습니다.
win-agent-old = 이 호스트는 에이전트를 지원하지 않습니다.
win-agent-old-note = 에이전트에는 64비트 Windows 10 1809, Windows Server 2019 이상이 필요하며, SSH 기본 셸이 PowerShell 또는 명령 프롬프트여야 합니다.
win-agent-blocked = 호스트의 보안 소프트웨어가 에이전트 파일을 제거했습니다. 보안 소프트웨어에서 허용한 후 다시 시도하세요.
win-agent-undone = 에이전트가 시작되지 않아 이번 설치를 취소했습니다.
win-agent-stopped = 에이전트가 실행 중이 아닙니다.
win-agent-uninstall-body = 모니터링, 데스크톱 미리보기, AI의 데스크톱 사용이 중지됩니다. 에이전트만 제거하면 SSH 연결에는 영향이 없습니다.
win-openssh-remove = OpenSSH 서버도 제거
win-openssh-remove-note = 제거 후에는 이 호스트에 연결할 수 없음
win-openssh-removing = OpenSSH 서버 제거 중…
win-openssh-removed = “{ $host }”에서 OpenSSH 서버를 제거했습니다. 호스트를 다시 시작하면 정리가 완료됩니다.
win-openssh-failed = “{ $host }”에서 OpenSSH 서버를 제거할 수 없습니다.
win-openssh-unconfirmed = “{ $host }”의 OpenSSH 서버가 제거되었는지 확인할 수 없습니다.
desktop-section = 데스크톱
desktop-loading = 데스크톱을 불러오는 중
desktop-locked = 잠김
desktop-locked-note = 잠금 해제 후 다시 표시됩니다
desktop-no-user = 로그인한 사용자 없음
desktop-no-user-note = 로그인 후 표시됩니다
desktop-other-user = 다른 사용자가 사용 중
desktop-other-user-note = 해당 사용자가 로그아웃하면 다시 표시됩니다
desktop-stopped = 미리보기 중지됨
desktop-stopped-note = 해당 호스트의 사용자가 중지함
desktop-reopen = 다시 켜기
desktop-off = 미리보기 꺼짐
desktop-open = 켜기
desktop-needs-agent = 에이전트가 설치되지 않음
desktop-needs-agent-note = 설치 후 데스크톱과 사용률이 표시됩니다
desktop-agent-unsupported = 에이전트를 지원하지 않는 호스트
desktop-agent-system-note = 64비트 Windows 10 1809, Windows Server 2019 이상이 필요합니다
desktop-agent-shell-note = SSH 기본 셸이 PowerShell 또는 명령 프롬프트여야 합니다
desktop-agent-admin = 관리자 계정 필요
desktop-agent-admin-note = 현재 계정 { $user }은(는) 관리자가 아니어서 에이전트를 설치할 수 없습니다
desktop-agent-stopped = 에이전트가 실행되지 않음
desktop-agent-newer = 에이전트 버전이 더 최신임
desktop-agent-newer-note = Rokan을 업데이트한 후 사용하세요
desktop-failed = 데스크톱을 불러올 수 없음
desktop-no-metrics = 사용률 데이터 없음
desktop-open-files = 파일 패널 열기
desktop-close-preview = 미리보기 끄기
desktop-open-preview = 미리보기 켜기
desktop-cards-option = 데스크톱 호스트를 카드로 표시
desktop-metrics-note = 카드의 사용률은 선택한 열을 따릅니다
desktop-monitors = 디스플레이 { $n }대
desktop-monitor = 디스플레이 { $n }
desktop-user = 로그인한 사용자
desktop-preview-setting = 개요에 데스크톱 미리보기 표시
desktop-next-monitor = 디스플레이 전환, 현재 { $n } / { $total }
desktop-picture = { $host }의 데스크톱 미리보기
desktop-ai-setting = AI의 데스크톱 사용 허용
desktop-ai-note = 액세스 키에도 데스크톱 권한이 필요합니다
desktop-ai-stopped = 해당 호스트의 사용자가 중지함 · { $when }
desktop-ai-allow = 다시 허용
desktop-setting-failed = “{ $host }” 데스크톱 설정 변경 실패 — { $reason }
win-manage-install-note = Windows에서는 에이전트로 호스트를 모니터링하고 프로세스와 서비스를 보며 데스크톱을 미리 볼 수 있습니다.

ui-nav-plugins = 플러그인
ui-plugins-search = 플러그인 검색
ui-plugins-all = 모든 플러그인
ui-plugins-place = 실행 위치
ui-plugins-about = 설명
ui-plugins-facts = 정보
ui-plugins-themes = 색상 테마
ui-plugins-from = 플러그인 제공
ui-plugins-open-host = 이 호스트의 플러그인 페이지 열기
ui-plugins-updates-count = 업데이트 가능 { $n }
