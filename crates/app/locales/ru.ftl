language-name = Русский

hosts-count =
    { $n ->
        [one] { $n } хост
        [few] { $n } хоста
        [many] { $n } хостов
       *[other] { $n } хоста
    }

time-just-now = только что
time-minutes-ago =
    { $n ->
        [one] { $n } минуту назад
        [few] { $n } минуты назад
        [many] { $n } минут назад
       *[other] { $n } минуты назад
    }
time-hours-ago =
    { $n ->
        [one] { $n } час назад
        [few] { $n } часа назад
        [many] { $n } часов назад
       *[other] { $n } часа назад
    }
time-today = сегодня в { $time }
time-tomorrow = завтра в { $time }
time-yesterday = вчера в { $time }
date-month-day =
    { $day } { $month ->
        [1] янв.
        [2] февр.
        [3] мар.
        [4] апр.
        [5] мая
        [6] июн.
        [7] июл.
        [8] авг.
        [9] сент.
        [10] окт.
        [11] нояб.
       *[12] дек.
    }
calendar-title =
    { $month ->
        [1] Январь
        [2] Февраль
        [3] Март
        [4] Апрель
        [5] Май
        [6] Июнь
        [7] Июль
        [8] Август
        [9] Сентябрь
        [10] Октябрь
        [11] Ноябрь
       *[12] Декабрь
    } { $year }
calendar-weekday =
    { $day ->
        [1] Пн
        [2] Вт
        [3] Ср
        [4] Чт
        [5] Пт
        [6] Сб
       *[7] Вс
    }

duration-short-week = { $n } нед
duration-short-day = { $n } дн
duration-short-hour = { $n } ч
duration-short-minute = { $n } мин
duration-short-second = { $n } с
duration-short-pair = { $first } { $second }
duration-seconds =
    { $s ->
        [one] { $s } с
        [few] { $s } с
        [many] { $s } с
       *[other] { $s } с
    }
duration-minutes =
    { $m ->
        [one] { $m } мин { $s } с
        [few] { $m } мин { $s } с
        [many] { $m } мин { $s } с
       *[other] { $m } мин { $s } с
    }
duration-hours =
    { $h ->
        [one] { $h } ч { $m } мин
        [few] { $h } ч { $m } мин
        [many] { $h } ч { $m } мин
       *[other] { $h } ч { $m } мин
    }
duration-days =
    { $d ->
        [one] { $d } д { $h } ч
        [few] { $d } д { $h } ч
        [many] { $d } д { $h } ч
       *[other] { $d } д { $h } ч
    }
remaining-minutes =
    { $m ->
        [one] { $m } мин
        [few] { $m } мин
        [many] { $m } мин
       *[other] { $m } мин
    }
remaining-hours =
    { $h ->
        [one] { $h } ч
        [few] { $h } ч
        [many] { $h } ч
       *[other] { $h } ч
    }

boot-root-missing = В связке ключей нет главного ключа. При сбросе старое хранилище сохранится под другим именем, хосты и группы останутся. Сохранённые пароли и закрытые ключи восстановить нельзя. Их придётся ввести заново.
    .windows = В диспетчере учётных данных Windows нет главного ключа. При сбросе старое хранилище сохранится под другим именем, хосты и группы останутся. Сохранённые пароли и закрытые ключи восстановить нельзя. Их придётся ввести заново.
    .linux = В системной связке ключей нет главного ключа. При сбросе старое хранилище сохранится под другим именем, хосты и группы останутся. Сохранённые пароли и закрытые ключи восстановить нельзя. Их придётся ввести заново.
boot-root-missing-recoverable = В связке ключей нет главного ключа. Данные для входа можно вернуть с помощью сохранённого ключа восстановления. Без него потребуется сброс.
    .windows = В диспетчере учётных данных Windows нет главного ключа. Данные для входа можно вернуть с помощью сохранённого ключа восстановления. Без него потребуется сброс.
    .linux = В системной связке ключей нет главного ключа. Данные для входа можно вернуть с помощью сохранённого ключа восстановления. Без него потребуется сброс.

hosts-column-name = Имя
hosts-column-host = Адрес
hosts-column-user = Пользователь
hosts-column-port = Порт
hosts-column-group = Группа
hosts-column-tags = Метки
hosts-column-last-used = Последний вход
hosts-column-auth = Способ входа
hosts-column-status = Статус
hosts-column-cpu = CPU
hosts-column-memory = Память
hosts-column-disk = Диск
hosts-column-load = Нагрузка
hosts-column-network = Сеть ↓ / ↑
hosts-column-uptime = Время работы
hosts-column-os = Система
hosts-column-latency = Пинг
hosts-column-actions = Действия
hosts-column-not-sortable = Сортировка по этому столбцу недоступна
hosts-ungrouped = Без группы
hosts-auth-password = Пароль
hosts-auth-key = Ключ SSH
hosts-auth-agent = Локальный ssh-agent
hosts-auth-keyboard-interactive = Интерактивный ввод
hosts-delete-in-use = { $name } — промежуточный хост для { $by }

editor-copy-name = Копия { $name }
editor-host-missing = Не указан хост
editor-port-invalid = Допустимые порты от 1 до 65535
editor-proxy-host-missing = Не указан хост прокси
editor-proxy-port-invalid = Допустимые порты прокси от 1 до 65535
editor-tags-invalid = До 16 меток длиной от 1 до 32 символов без запятых и управляющих символов
editor-password-reentry = Адрес изменился. Введите пароль заново
editor-proxy-password-reentry = Адрес изменился. Введите пароль прокси заново
editor-password-clear-undone = Изменено в другом месте. Удаление пароля отменено
editor-proxy-password-clear-undone = Изменено в другом месте. Удаление пароля прокси отменено
editor-host-key-not-found = Ключ хоста не найден
editor-deployment-no-action = Для этой записи о развёртывании нет действий
editor-keepalive-off = Выкл.
editor-keepalive-seconds =
    { $seconds ->
        [one] { $seconds } с
        [few] { $seconds } с
        [many] { $seconds } с
       *[other] { $seconds } с
    }
editor-startup-invalid = Команда запуска должна занимать одну строку до 1024 символов
editor-test-passed =
    { $latency ->
        [one] { $latency } мс · { $system } · Отпечаток { $fingerprint }
        [few] { $latency } мс · { $system } · Отпечаток { $fingerprint }
        [many] { $latency } мс · { $system } · Отпечаток { $fingerprint }
       *[other] { $latency } мс · { $system } · Отпечаток { $fingerprint }
    }
editor-test-passed-bare =
    { $latency ->
        [one] { $latency } мс · Отпечаток { $fingerprint }
        [few] { $latency } мс · Отпечаток { $fingerprint }
        [many] { $latency } мс · Отпечаток { $fingerprint }
       *[other] { $latency } мс · Отпечаток { $fingerprint }
    }

deployment-write-pending = Ожидает записи
deployment-write-unknown = Неясно
deployment-write-written = Записано
deployment-write-already-present = Уже есть
deployment-write-already-present-restricted = Уже есть с ограничениями
deployment-write-unsupported = Не поддерживается
deployment-write-failed = Ошибка
deployment-verify-not-run = Не проверен
deployment-verify-verified = Проверено
deployment-verify-verified-second-factor = Проверено (нужен второй фактор)
deployment-verify-rejected = Проверка не пройдена
deployment-verify-pending = Ожидает проверки
deployment-detail-rejected = Возможные причины — избыточные права на каталог или файл, нестандартный путь AuthorizedKeysFile или ограничения существующей записи
deployment-detail-unsupported = Открытый ключ для ручного добавления
deployment-source-external = Внешнее развёртывание
deployment-revoke-sent = Отзыв
deployment-revoke-revoked = Отозвано
deployment-revoke-kept = Не отозвано
deployment-revoke-manual = Удалите вручную
deployment-revoke-no-line = Строки больше нет на хосте
deployment-revoke-no-file = Файла authorized_keys больше нет на хосте
deployment-revoke-by-confirmation = Отзыв подтверждён вручную
deployment-revoke-still-accepted = Хост по-прежнему принимает этот открытый ключ. Проверьте AuthorizedKeysFile
deployment-revoke-unchecked = Приём ключа хостом не проверен
deployment-revoke-ambiguous = В authorized_keys несколько одинаковых строк
deployment-revoke-changed = Строка изменилась при отзыве
deployment-revoke-denied = Нет прав на запись
deployment-revoke-failed = Не удалось отозвать
deployment-revoke-target-changed = Адрес изменился
deployment-revoke-no-record = Строка не зафиксирована
deployment-revoke-in-use = Также используется в { $by }

keys-default-name = Ключ ed25519 { $date }
keys-delete-in-use = Используется в { $by }
keys-deploy-busy = Идёт развёртывание
keys-record-added = Добавлено

theme-builtin-dark = Тёмная
settings-theme-not-found = Тема не найдена
settings-theme-invalid = Неверный файл темы
settings-language-invalid = Неверный тег языка
settings-shortcut-key = Клавиша не поддерживается
settings-shortcut-terminal = Это сочетание клавиш зарезервировано для терминала
settings-shortcut-reserved = Зарезервировано системой или меню
settings-shortcut-modifier = Нужна клавиша Command или Control
    .windows = Нужна клавиша Ctrl
    .linux = Нужна клавиша Ctrl

error-data-dir-locked = Каталог данных занят другим процессом Rokan
error-data-dir-io = Нет доступа к каталогу данных для чтения или записи
error-io = Ошибка чтения или записи файла
error-themes-unreadable = Не удалось прочитать папку тем { $file }. Доступна только встроенная тема
error-unavailable = Сейчас недоступно
error-terminal-thread = Не удалось запустить поток обновления терминала.
error-local-user-unknown = Имя локального пользователя неизвестно
error-keystore-unavailable = Связка ключей недоступна
    .windows = Диспетчер учётных данных Windows недоступен
    .linux = Системная связка ключей недоступна
error-keystore-rejected = Доступ к связке ключей запрещён
    .linux = Доступ к системной связке ключей запрещён
error-root-change-interrupted = Смена главного ключа прервана. Чтобы продолжить, закройте и снова откройте Rokan.
error-keystore-changed = Запись в связке ключей изменилась во время сохранения в Rokan. Повторите попытку.
    .windows = Запись в диспетчере учётных данных Windows изменилась во время сохранения в Rokan. Повторите попытку.
    .linux = Запись в системной связке ключей изменилась во время сохранения в Rokan. Повторите попытку.
error-keystore-unconfirmed = Rokan не удалось подтвердить изменение в связке ключей. Перезапустите Rokan и проверьте, какой пароль действует.
    .windows = Rokan не удалось подтвердить изменение в диспетчере учётных данных Windows. Перезапустите Rokan и проверьте, какой пароль действует.
    .linux = Rokan не удалось подтвердить изменение в системной связке ключей. Перезапустите Rokan и проверьте, какой пароль действует.
error-vault-slots = Запись хранилища в связке ключей повреждена или не поддерживается
    .windows = Запись хранилища в диспетчере учётных данных Windows повреждена или не поддерживается
    .linux = Запись хранилища в системной связке ключей повреждена или не поддерживается
error-vault-mismatch = База данных и запись в связке ключей относятся к разным хранилищам
    .windows = База данных и запись в диспетчере учётных данных Windows относятся к разным хранилищам
    .linux = База данных и запись в системной связке ключей относятся к разным хранилищам
error-vault-root-reappeared = При запуске изменилась запись в связке ключей
    .windows = При запуске изменилась запись в диспетчере учётных данных Windows
    .linux = При запуске изменилась запись в системной связке ключей
error-vault-recovery-needed = После прерванного сброса остались файлы, которые нужно восстановить вручную
error-vault-format =
    { $version ->
        [one] Версия формата данных для входа { $version } не поддерживается
        [few] Версия формата данных для входа { $version } не поддерживается
        [many] Версия формата данных для входа { $version } не поддерживается
       *[other] Версия формата данных для входа { $version } не поддерживается
    }
error-vault-store = Ошибка базы данных
error-vault-crypto = Не удалось расшифровать данные для входа
error-vault-rng = Источник случайных чисел недоступен
error-vault-wrong-password = Неверный пароль
error-recovery-word-count =
    { $count ->
        [one] В ключе восстановления должно быть 24 слова. Введено слов — { $count }.
        [few] В ключе восстановления должно быть 24 слова. Введено слов — { $count }.
        [many] В ключе восстановления должно быть 24 слова. Введено слов — { $count }.
       *[other] В ключе восстановления должно быть 24 слова. Введено слов — { $count }.
    }
error-recovery-unknown-word =
    { $position ->
        [one] Слово № { $position } не входит в словарь ключей восстановления.
        [few] Слово № { $position } не входит в словарь ключей восстановления.
        [many] Слово № { $position } не входит в словарь ключей восстановления.
       *[other] Слово № { $position } не входит в словарь ключей восстановления.
    }
error-recovery-checksum = Ключ восстановления недействителен. Проверьте, все ли слова скопированы верно.
error-recovery-other-vault = Этот ключ восстановления относится к другому хранилищу Rokan.
error-vault-not-recoverable = Данные повреждены. Ключ восстановления не поможет их вернуть.
error-password-empty = Введите пароль.
error-backup-password = Для экспорта резервной копии введите пароль блокировки.
error-backup-not-a-backup = Это не резервная копия Rokan.
error-backup-too-large = Файл резервной копии слишком велик.
error-backup-other-root = Для этой копии нужен другой ключ восстановления. Введите ключ той установки Rokan, где создана копия.
error-backup-other-vault = Копия относится к другому хранилищу Rokan с тем же ключом восстановления. Здесь её восстановить нельзя.
error-backup-damaged = Файл резервной копии повреждён или изменён.
error-backup-unsafe = Данные копии не прошли проверку. Восстановление невозможно.
error-backup-in-data-dir = Сохраните копию за пределами папки данных Rokan.
error-restore-stale = Результат проверки копии устарел. Выберите файл заново.
error-restore-may-finish = { $error } При следующем запуске Rokan восстановление всё ещё может завершиться. Чтобы этого избежать, отмените его.
error-restore-item-missing = Восстановление не завершено. В связке ключей нет нужной записи.
    .windows = Восстановление не завершено. В диспетчере учётных данных Windows нет нужной записи.
    .linux = Восстановление не завершено. В системной связке ключей нет нужной записи.
error-restore-staged = Восстановление ожидает завершения. Сначала перезапустите Rokan.
error-vault-password-required = На этом компьютере нет системной службы ключей, поэтому нужен пароль блокировки.
lock-wait =
    { $seconds ->
        [one] Слишком много неверных попыток. Повторите через { $seconds } секунду.
        [few] Слишком много неверных попыток. Повторите через { $seconds } секунды.
        [many] Слишком много неверных попыток. Повторите через { $seconds } секунд.
       *[other] Слишком много неверных попыток. Повторите через { $seconds } секунды.
    }
error-connection-not-found = Хост не найден
error-connection-in-use =
    { $count ->
        [one] Промежуточный хост для { $count } хоста
        [few] Промежуточный хост для { $count } хостов
        [many] Промежуточный хост для { $count } хостов
       *[other] Промежуточный хост для { $count } хостов
    }
error-connection-jump-cycle = Цепочка промежуточных хостов включает сам хост
error-connection-nested-jump = У промежуточного хоста не может быть своих промежуточных хостов или прокси
error-connection-incomplete = Проверьте настройки хоста
error-connection-invalid = Неверное значение поля «{ $field }»
error-host-settings-changed = Настройки хоста изменились во время операции. Повторите попытку
error-connection-changed = Настройки этого хоста изменены в другом месте
error-key-need-passphrase = Закрытый ключ зашифрован. Нужна парольная фраза
error-key-bad-passphrase = Неверная парольная фраза
error-key-too-many-rounds = Слишком много раундов шифрования ключа
error-key-name = Имя ключа должно содержать от 1 до 64 символов без управляющих знаков
error-key-unsupported = Тип ключа { $algorithm } не поддерживается
error-key-malformed = Неверный закрытый ключ OpenSSH
error-key-not-found = Ключ не найден
error-key-deploying = Идёт развёртывание ключа
error-key-in-use =
    { $count ->
        [one] Используется для { $count } хоста
        [few] Используется для { $count } хостов
        [many] Используется для { $count } хостов
       *[other] Используется для { $count } хостов
    }
error-ssh-io = Ошибка сети
error-ssh-timeout = Время подключения истекло
error-ssh-proxy = Ошибка прокси
error-ssh-host-key-rejected = Ключ хоста отклонён
error-ssh-auth = Ошибка аутентификации
error-ssh-protocol = Ошибка протокола SSH
error-ssh-host-key = Нет доверия к ключу хоста { $host }
error-ssh-channel = Ошибка канала сеанса
error-locked = Rokan заблокирован
error-command-output = Превышен лимит вывода команды
error-command-deadline = Время выполнения команды истекло
error-deployment-changed = Запись о развёртывании или адрес изменились. Список обновлён
error-key-revoke-no-alternative = Нет другого проверенного способа входа
error-key-revoke-confirm = Не удалось выполнить интерактивный запрос для другого способа входа
error-key-revoke-rejected = Другой способ входа отклонён. Это возможно и для ключа агента, требующего касания. Выберите иной способ или удалите открытый ключ вручную
error-key-revoke-in-use =
    { $count ->
        [one] Используется для { $count } другого хоста этой учётной записи
        [few] Используется для { $count } других хостов этой учётной записи
        [many] Используется для { $count } других хостов этой учётной записи
       *[other] Используется для { $count } других хостов этой учётной записи
    }
error-key-revoke-first =
    { $count ->
        [one] Осталось отозвать { $count } развёртывание.
        [few] Осталось отозвать { $count } развёртывания.
        [many] Осталось отозвать { $count } развёртываний.
       *[other] Осталось отозвать { $count } развёртываний.
    }
error-key-revoke-kept = Не отозвано — { $reason }
error-forward-port-in-use = Порт занят
error-forward-permission-denied = Нет прав на прослушивание порта
error-forward-bind = Не удалось начать прослушивание порта
error-import-stale = Предпросмотр устарел
error-import-bad-index = Выбор для импорта не совпадает с предпросмотром
error-import-overwrite-twice = Две строки перезаписывают один хост
error-import-key-unconfirmed = Закрытый ключ для импорта не подтверждён
error-source-not-found = Файл { $file } не найден
error-source-unreadable = Не удалось прочитать { $file }
error-source-too-large = Файл { $file } слишком велик
error-source-not-utf8 = Файл { $file } не содержит текст UTF-8
error-source-malformed-line =
    { $line ->
        [one] { $file }, строка { $line } — ошибка формата
        [few] { $file }, строка { $line } — ошибка формата
        [many] { $file }, строка { $line } — ошибка формата
       *[other] { $file }, строка { $line } — ошибка формата
    }
error-source-malformed = { $file } — ошибка формата
error-source-version =
    { $version ->
        [one] Версия формата { $version } не поддерживается
        [few] Версия формата { $version } не поддерживается
        [many] Версия формата { $version } не поддерживается
       *[other] Версия формата { $version } не поддерживается
    }
error-file-not-found = Нет такого файла или каталога
error-file-permission = Доступ запрещён
error-file-unsupported = Хост не поддерживает эту операцию
error-file-refused = Хост отклонил операцию
error-file-protocol = Ответ хоста нарушает протокол SFTP
error-file-too-many = Слишком много элементов для вывода списка
error-file-timeout = Хост не ответил
error-file-closed = Сеанс SFTP закрыт
error-file-local-not-found = Нет такого локального файла или каталога
error-file-local-permission = Нет доступа к локальному файлу
error-file-local-full = Локальный диск заполнен
error-file-local = Ошибка чтения или записи локального файла
error-file-invalid = Неверный путь
error-file-exists = Объект уже существует
error-file-not-a-file = Это не обычный файл
error-file-busy = Файл уже передаётся
error-file-cannot-replace = Хост не может заменить файл. Удалите его и повторите передачу
error-file-source-changed = Исходный файл изменился во время передачи
error-file-mismatch = Содержимое не прошло проверку
error-file-unverified = Не удалось проверить содержимое после передачи
error-file-unconfirmed = На последнем этапе связь прервалась. Проверьте целевой файл

files-not-connected = Сеанс не подключён
files-no-session = В этом сеансе нет удалённых файлов
files-reveal-hidden = Скрытые файлы не показаны
files-list-changed = Список изменился. Повторите попытку
files-route-changed = Настройки хоста изменились. Для продолжения просмотра подключитесь заново
files-not-usable = Действие с «{ $name }» невозможно из-за неверного имени файла
files-invalid-name = Имя не может быть пустым или содержать /
files-name-exists = Элемент с таким именем уже есть
files-delete-failed = Не удалось удалить «{ $name }» — { $reason }
files-move-not-folder = Место назначения не является папкой
files-move-into-itself = Нельзя переместить «{ $name }» внутрь себя
files-move-failed = Не перемещено — { $name } ({ $reason })
files-move-unconfirmed = Результат для { $name } неизвестен ({ $reason }). Проверьте место назначения
files-mode-kind = Права задаются только для файлов и папок. Для «{ $name }» это невозможно
files-mode-unknown = Хост не сообщил права доступа
files-mode-unconfirmed = Объект изменился или права не применены
files-mode-failed = Не удалось изменить права для «{ $name }» — { $reason }
files-special = «{ $name }» — специальный файл. Передача невозможна
files-column-name = Имя
files-column-size = Размер
files-column-modified = Изменён
files-column-mode = Права
files-column-owner = Владелец
transfer-not-found = Этой передачи больше нет
transfer-folder-link = «{ $name }» — символическая ссылка на папку. Переход по ней пропущен
transfer-status-verifying = Проверка
transfer-status-reconnecting = Связь прервана, идёт переподключение
transfer-note-restarted-unverifiable = Хост не смог проверить переданную часть. Передача начата заново
transfer-note-restarted-mismatch = Переданная часть отличается от оригинала. Передача начата заново
transfer-note-resumed = Продолжено с { $size }
transfer-status-queued =
    { $n ->
        [one] В очереди № { $n }
        [few] В очереди № { $n }
        [many] В очереди № { $n }
       *[other] В очереди № { $n }
    }
transfer-status-paused = Приостановлено
transfer-status-waiting = Файл уже существует
transfer-note-skipped =
    { $n ->
        [one] Пропущено { $n }
        [few] Пропущено { $n }
        [many] Пропущено { $n }
       *[other] Пропущено { $n }
    }
transfer-status-failed-part = { $reason } · Передано { $size }
transfer-eta = Ещё ≈ { $time }
transfer-about = около { $time }
transfer-section-running = В работе
transfer-section-queued = Ожидание
transfer-section-failed = Ошибка
transfer-section-done = Завершено
transfer-status-preparing = Чтение папки
transfer-folder-name =
    { $n ->
        [one] { $name }/ ({ $n } файл)
        [few] { $name }/ ({ $n } файла)
        [many] { $name }/ ({ $n } файлов)
       *[other] { $name }/ ({ $n } файла)
    }
transfer-files-failed =
    { $n ->
        [one] Ошибка передачи { $n } файла — { $reason }
        [few] Ошибка передачи { $n } файлов — { $reason }
        [many] Ошибка передачи { $n } файлов — { $reason }
       *[other] Ошибка передачи { $n } файлов — { $reason }
    }
transfer-summary-count =
    { $n ->
        [one] В работе { $n }
        [few] В работе { $n }
        [many] В работе { $n }
       *[other] В работе { $n }
    }
transfer-send-stopped = Отправка не завершена
transfer-edit-stopped = Скачивание не завершено
transfer-edit-failed = Не удалось отправить «{ $name }» обратно — { $reason }
transfer-edit-changed = Файл «{ $name }» мог измениться на хосте. Вернитесь в Rokan, чтобы перезаписать или пропустить его.
transfer-send-no-dir = Не удалось создать закрытый каталог на хосте
transfer-send-disconnected = Сеанс отключён. Для отправки подключитесь заново
transfer-send-route-changed = После открытия сеанса настройки хоста изменились. Для отправки подключитесь заново
document-changed = Файл на хосте изменился. Ваши изменения ещё не сохранены
document-save-failed = Не удалось сохранить: { $reason }
document-reload = Загрузить заново
document-read-only = Нет прав на запись. Файл открыт только для чтения
document-read-only-encoding = Сохранение в { $encoding } изменит исходное содержимое. Файл открыт только для чтения
document-unencodable = Есть символы, которых нет в { $encoding }
document-binary = Невозможно показать как текст
document-binary-size = Двоичный файл · { $size }
document-loading = Загрузка { $percent }% · { $loaded } / { $size }
document-saving = Сохранение { $percent }% · { $sent } / { $size }
document-position = { $percent }% · { $at } / { $size }
document-cursor = Строка { $line }, столбец { $column }
document-wrap = Перенос строк
document-mixed = Смешанные
document-plain = Обычный текст
document-unsaved = Не сохранено
document-close-title = Сохранить изменения в «{ $name }»?
document-close-note = Если не сохранить, изменения будут потеряны.
document-discard = Не сохранять
document-find = Найти
document-replace-with = Заменить на
document-replace-all = Заменить все
document-goto = Перейти
document-goto-placeholder = Номер строки или процент
document-goto-invalid = Введите номер строки или 0–100%
document-find-line = Искомый текст не может содержать переносы строк
document-shrunk = Файл на хосте стал короче или был заменён
monitor-info-unavailable = Не удалось обновить конфигурацию хоста.
monitor-info-model = Модель
monitor-info-frequency = Базовая частота
monitor-info-memory = Всего памяти
monitor-info-swap = Всего подкачки
monitor-info-device = Устройство
monitor-info-os = ОС
monitor-info-kernel = Ядро
monitor-info-arch = Архитектура
monitor-info-virtualization = Виртуализация
monitor-info-bare-metal = Физический сервер
monitor-info-macos-vm = Виртуальная машина macOS
monitor-info-unknown = Неизвестно
monitor-info-yes = Да
monitor-info-no = Нет
monitor-info-intel =
    { $id ->
        [one] GPU Intel { $id }
        [few] GPU Intel { $id }
        [many] GPU Intel { $id }
       *[other] GPU Intel { $id }
    }
monitor-info-amd =
    { $id ->
        [one] GPU AMD { $id }
        [few] GPU AMD { $id }
        [many] GPU AMD { $id }
       *[other] GPU AMD { $id }
    }
monitor-info-nvidia =
    { $id ->
        [one] GPU NVIDIA { $id }
        [few] GPU NVIDIA { $id }
        [many] GPU NVIDIA { $id }
       *[other] GPU NVIDIA { $id }
    }
monitor-info-generic =
    { $id ->
        [one] GPU { $id }
        [few] GPU { $id }
        [many] GPU { $id }
       *[other] GPU { $id }
    }
monitor-alert-cpu =
    { $limit ->
        [one] Загрузка CPU выше { $limit }% уже минуту
        [few] Загрузка CPU выше { $limit }% уже минуту
        [many] Загрузка CPU выше { $limit }% уже минуту
       *[other] Загрузка CPU выше { $limit }% уже минуту
    }
monitor-alert-memory =
    { $limit ->
        [one] Использование памяти выше { $limit }% уже минуту
        [few] Использование памяти выше { $limit }% уже минуту
        [many] Использование памяти выше { $limit }% уже минуту
       *[other] Использование памяти выше { $limit }% уже минуту
    }
monitor-alert-disk =
    { $percent ->
        [one] { $path } заполнен на { $percent }%
        [few] { $path } заполнен на { $percent }%
        [many] { $path } заполнен на { $percent }%
       *[other] { $path } заполнен на { $percent }%
    }
monitor-alert-disk-full = Заполнение диска превысило порог оповещения
monitor-status-starting = Чтение…
monitor-status-slow = Каждые 5 с
monitor-status-paused = Пауза — достигнут лимит сеансов хоста
monitor-status-unsupported = Не поддерживается на этом хосте
monitor-status-needs-agent = Установите агент для мониторинга ресурсов этого Mac
monitor-needs-agent-detail = Агент показывает использование ресурсов, список процессов и сведения о системе.
monitor-latency =
    { $ms ->
        [one] { $ms } мс
        [few] { $ms } мс
        [many] { $ms } мс
       *[other] { $ms } мс
    }
monitor-agent-unsupported-system = Агент пока не поддерживает эту систему.
monitor-agent-absent = Установите небольшой агент на хост для хранения истории за сутки даже без подключения.
monitor-agent-authorizing = Предоставление доступа…
monitor-agent-installing = Установка агента…
ui-system-agent = Агент
monitor-agent-active = Работает
monitor-agent-version = Работает · { $version }
monitor-agent-running = Агент работает.
monitor-agent-removing = Удаление агента…
monitor-agent-root-note = Агент работает от имени root.
monitor-agent-upgrading = Обновление агента…
monitor-agent-stopped = Агент не запущен.
monitor-agent-denied = У этой учётной записи пока нет доступа к агенту.
monitor-agent-app-outdated = Версия агента на хосте новее. Для работы с ним обновите Rokan.
monitor-agent-no-init = На хосте нет systemd. Установка агента невозможна.
monitor-agent-fail-root = Для установки агента нужны права root. Войдите как root или настройте sudo для этой учётной записи.
monitor-agent-fail-password = Неверный пароль sudo.
monitor-agent-fail-sudoer = Пользователя { $user } нет в sudoers. Получить права root невозможно.
monitor-agent-fail-tty = На этом хосте для sudo нужен терминал. Для установки агента войдите как root.
monitor-agent-fail-foreign = На хосте уже есть одноимённая запись автозапуска, созданная вне Rokan.
monitor-agent-fail-start = Агент установлен, но запустить его не удалось.
monitor-agent-fail-older = На хосте оставлена более новая версия агента.
monitor-agent-reinstall = Переустановить
monitor-agent-authorize = Разрешить доступ
monitor-agent-retry = Повторить
prompt-sudo-title = Нужны права администратора
prompt-sudo-install = Для установки агента на { $host } нужны права root. Введите пароль sudo пользователя { $user }.
prompt-sudo-authorize = Чтобы разрешить этой учётной записи доступ к агенту на { $host }, нужны права root. Введите пароль sudo пользователя { $user }.
prompt-sudo-uninstall = Для удаления агента с { $host } нужны права root. Введите пароль sudo пользователя { $user }.
prompt-sudo-note = Пароль нужен только для этой операции и не будет сохранён.
prompt-sudo-wrong = Неверный пароль. Повторите попытку.
agent-uninstall-title = Удалить агент?
agent-uninstall-body = С хоста { $host } будут удалены агент и история мониторинга. Сохранённые сеансы этой учётной записи завершатся.
agent-uninstall-others =
    { $count ->
        [one] Другие учётные записи на хосте ({ $count }) также потеряют доступ к агенту.
        [few] Другие учётные записи на хосте ({ $count }) также потеряют доступ к агенту.
        [many] Другие учётные записи на хосте ({ $count }) также потеряют доступ к агенту.
       *[other] Другие учётные записи на хосте ({ $count }) также потеряют доступ к агенту.
    }
monitor-agent-busy = Агент занят. Повторите попытку после завершения операции.
monitor-agent-changed = Подключение изменилось. Подтвердите ещё раз.
monitor-agent-pending-firewall = Пока изменения межсетевого экрана ждут подтверждения, заменить или удалить агент нельзя.
monitor-agent-failed-upload = Не удалось скопировать агент на хост.
monitor-agent-failed-checksum = Копия на хосте не совпадает с оригиналом.
monitor-agent-failed-execute = Не удалось установить или запустить агент на этом хосте.
monitor-agent-failed-stop = Запущенный агент не остановился.
monitor-agent-failed-remove = Не удалось удалить файлы агента.
monitor-agent-failed-paused = Хост отклонил дополнительный канал. Повторите попытку позже.
monitor-agent-failed-other = Не удалось изменить агент.
monitor-agent-failed-locked = Rokan заблокирован.
monitor-agent-uninstall-action = Удалить
processes-status-off = Мониторинг ресурсов отключён
processes-status-waiting = Ожидание подключения
processes-status-loading = Загрузка процессов…
processes-status-paused = Пауза — достигнут лимит сеансов хоста
processes-status-unsupported = Список процессов хоста недоступен
processes-status-needs-agent = Установите агент для просмотра процессов этого Mac
processes-too-many = Слишком много процессов для вывода списка
processes-row-gone = Процесса больше нет в списке
processes-row-busy = Идёт отправка сигнала процессу
processes-denied = Хост запретил завершение процесса
processes-changed = Процесс уже отличается от указанного в списке
processes-foreign = На этом хосте нельзя завершать процессы
processes-unknown = Неизвестно, отправлен ли сигнал
processes-confirm-end = Завершить «{ $name }»?
processes-confirm-kill = Принудительно завершить «{ $name }»?
processes-confirm-end-note =
    { $pid ->
        [one] PID { $pid }, пользователь { $user }. Запрос завершения (TERM) позволит процессу выполнить очистку перед выходом.
        [few] PID { $pid }, пользователь { $user }. Запрос завершения (TERM) позволит процессу выполнить очистку перед выходом.
        [many] PID { $pid }, пользователь { $user }. Запрос завершения (TERM) позволит процессу выполнить очистку перед выходом.
       *[other] PID { $pid }, пользователь { $user }. Запрос завершения (TERM) позволит процессу выполнить очистку перед выходом.
    }
processes-confirm-kill-note =
    { $pid ->
        [one] PID { $pid }, пользователь { $user }. Процесс завершится немедленно (KILL). Несохранённые данные будут потеряны.
        [few] PID { $pid }, пользователь { $user }. Процесс завершится немедленно (KILL). Несохранённые данные будут потеряны.
        [many] PID { $pid }, пользователь { $user }. Процесс завершится немедленно (KILL). Несохранённые данные будут потеряны.
       *[other] PID { $pid }, пользователь { $user }. Процесс завершится немедленно (KILL). Несохранённые данные будут потеряны.
    }
processes-state-running = Выполняется
processes-state-sleeping = Спит
processes-state-disk = Ожидание диска
processes-state-stopped = Остановлен
processes-state-traced = Трассировка
processes-state-zombie = Зомби
processes-state-idle = Простой
processes-column-name = Имя
processes-column-pid = PID
processes-column-user = Логин
processes-column-cpu = CPU
processes-column-memory = Память
processes-column-threads = Потоки
processes-column-state = Состояние
processes-column-command = Команда
transfers-column-direction = Направление
transfers-column-name = Имя
transfers-column-host = Хост
transfers-column-from = Откуда
transfers-column-to = Локальная папка
transfers-column-size = Размер
transfers-column-progress = Статус
transfers-column-speed = Скорость
transfers-column-actions = Действия

incomplete-unsupported-option =
    { $line ->
        [one] { $option } не поддерживается ({ $file }:{ $line })
        [few] { $option } не поддерживается ({ $file }:{ $line })
        [many] { $option } не поддерживается ({ $file }:{ $line })
       *[other] { $option } не поддерживается ({ $file }:{ $line })
    }
incomplete-unknown-option =
    { $line ->
        [one] Неизвестный параметр { $option } ({ $file }:{ $line })
        [few] Неизвестный параметр { $option } ({ $file }:{ $line })
        [many] Неизвестный параметр { $option } ({ $file }:{ $line })
       *[other] Неизвестный параметр { $option } ({ $file }:{ $line })
    }
incomplete-unsupported-match =
    { $line ->
        [one] Match { $criterion } не поддерживается ({ $file }:{ $line })
        [few] Match { $criterion } не поддерживается ({ $file }:{ $line })
        [many] Match { $criterion } не поддерживается ({ $file }:{ $line })
       *[other] Match { $criterion } не поддерживается ({ $file }:{ $line })
    }
incomplete-bad-line =
    { $line ->
        [one] Ошибка разбора строки ({ $file }:{ $line })
        [few] Ошибка разбора строки ({ $file }:{ $line })
        [many] Ошибка разбора строки ({ $file }:{ $line })
       *[other] Ошибка разбора строки ({ $file }:{ $line })
    }
incomplete-include-failed =
    { $line ->
        [one] Ошибка Include ({ $file }:{ $line })
        [few] Ошибка Include ({ $file }:{ $line })
        [many] Ошибка Include ({ $file }:{ $line })
       *[other] Ошибка Include ({ $file }:{ $line })
    }
incomplete-unresolved-token = Нельзя раскрыть { $token } в { $option }
incomplete-invalid-value = Неверное значение поля «{ $field }»
incomplete-unknown-field = Неизвестное поле { $field }
incomplete-nested-jump = У промежуточного хоста { $hop } есть свой промежуточный хост
incomplete-jump-not-imported = Промежуточный хост { $hop } не импортирован
incomplete-missing-user = Не указан пользователь
incomplete-no-auth-method = Нет способа аутентификации
incomplete-key-unusable =
    Закрытый ключ «{ $path }» — { $problem ->
        [missing] Не найден
        [unreadable] Нет доступа на чтение
        [too_large] Слишком большой файл
        [format] Неизвестный формат
        [unsupported] Неподдерживаемый тип
        [certificate] Сертификат вместо закрытого ключа
        [needs_passphrase] Нужна парольная фраза
        [bad_passphrase] Неверная парольная фраза
        [too_many_rounds] Слишком много раундов шифрования
        [skipped] Не импортирован
       *[changed] Изменён после предпросмотра
    }
incomplete-key-not-found = В хранилище нет ключа с отпечатком { $fingerprint }
incomplete-key-auth-unsupported = Аутентификация по ключу не импортирована. Привяжите ключ вручную
incomplete-proxy-unsupported = Тип прокси не поддерживается

import-row-action-invalid = Действие недоступно для этой строки
import-key-fixed = Ключ недоступен для выбора
import-stale-reloaded = Предпросмотр устарел и был обновлён
import-password-failed = Не удалось расшифровать пароль. Он не импортирован
import-reason-unavailable = Причина неизвестна
import-duplicate-existing = Дубликат «{ $name }»
import-duplicate-batch = Дубликат «{ $name }» в этом импорте
import-auth-key-file = Ключ { $file }
import-duplicate-shared = Дубликат «{ $name }», как и { $others }. Для перезаписи выберите один
import-change-jump = Промежуточные хосты различаются
import-change-proxy = Прокси различаются
import-change-auth = Способы аутентификации различаются
import-key-in-vault = В хранилище
import-key-importable = Можно импортировать
import-key-problem =
    { $problem ->
        [missing] Не найден
        [unreadable] Нет доступа на чтение
        [too_large] Слишком большой файл
        [format] Неизвестный формат
        [unsupported] Неподдерживаемый тип
        [certificate] Сертификат вместо закрытого ключа
        [needs_passphrase] Нужна парольная фраза
        [bad_passphrase] Неверная парольная фраза
        [too_many_rounds] Слишком много раундов шифрования
        [skipped] Не импортирован
       *[changed] Изменён после предпросмотра
    }
import-skip-no-host = Не указан хост
import-skip-trashed = В корзине
import-skip-not-ssh = Не SSH-хост
import-skip-invalid-host = Неверный хост
import-skip-invalid-row = Неверная строка

prompt-not-current = Запрос не первый в очереди
prompt-answer-count = Число ответов не соответствует запросу

session-local = Локально
session-not-found = Сеанс не найден
session-tab-not-found = Вкладка не найдена
session-pane-not-found = Панель не найдена
session-ratio-invalid = Коэффициент деления должен быть конечным числом
session-not-reconnectable = Переподключение к сеансу невозможно
session-disconnect-server = Соединение закрыто сервером
session-disconnect-keepalive = Истекло время ожидания keepalive
session-disconnect-io = Ошибка сети
session-disconnect-local = Соединение закрыто локально
session-status-connecting = Подключение
session-status-connected = Подключено
session-status-disconnected = Отключено · { $reason }
session-status-reconnecting =
    { $secs ->
        [one] Повтор через { $secs } с · Попытка { $attempt }
        [few] Повтор через { $secs } с · Попытка { $attempt }
        [many] Повтор через { $secs } с · Попытка { $attempt }
       *[other] Повтор через { $secs } с · Попытка { $attempt }
    }
session-status-failed = Ошибка · { $message }
session-status-agent-removed = Сеанс завершён — агент удалён
session-status-exited =
    { $code ->
        [one] Завершено · Код { $code }
        [few] Завершено · Код { $code }
        [many] Завершено · Код { $code }
       *[other] Завершено · Код { $code }
    }
session-status-exited-unknown = Завершено
session-notice-bell = Звонок
session-notice-local = Локальный терминал
ui-session-agent-forwarding-refused = Сервер отклонил проброс локального ssh-agent.
session-keep-no-agent = Сеанс не сохраняется. На хосте нет агента Rokan.
session-keep-version = Сеанс не сохраняется. Агент хоста несовместим с этой версией Rokan.
session-keep-failed = Сохранение недоступно. Агент Rokan на хосте не смог запустить сеанс.
session-keep-encoding = Сеанс не сохраняется. Кодировка в настройках хоста отличается от UTF-8.
ui-session-keep-ready = На хосте установлен агент Rokan. Все новые терминалы будут сохраняться.
session-end-title = Завершить этот сеанс?
session-end-message = Сохранённый сеанс на { $host } и все программы в нём завершатся.
session-end-action = Завершить сеанс
session-end-failed = Не удалось завершить сеанс.
session-reconnected-note = ── Связь прервана { $lost }, восстановлена { $back } ──

command-control-characters = Командная строка не может содержать переносы строк и управляющие символы.
command-not-found = Записи больше нет в истории
search-command-detail = История команд
search-file-detail = { $host } · { $path }

forward-not-found = Правило проброса или хост больше не существует
forward-reconnect-lost = Связь прервана, идёт переподключение
forward-reconnecting =
    { $secs ->
        [one] Повтор через { $secs } с · Попытка { $attempt }
        [few] Повтор через { $secs } с · Попытка { $attempt }
        [many] Повтор через { $secs } с · Попытка { $attempt }
       *[other] Повтор через { $secs } с · Попытка { $attempt }
    }
forward-status-stopped = Остановлен
forward-status-starting = Запуск
forward-status-running =
    { $open ->
        [one] Подключений { $open } · { $traffic }
        [few] Подключений { $open } · { $traffic }
        [many] Подключений { $open } · { $traffic }
       *[other] Подключений { $open } · { $traffic }
    }
forward-speed = ↓ { $received } ↑ { $sent }
forward-target-dynamic = Задаётся клиентом
forward-target-local = Локально { $address }
forward-event-created = Создано
forward-event-enabled = Включено
forward-event-enabled-auto = Включено вместе с { $host }
forward-event-disabled = Отключено
forward-event-failed = Ошибка · { $reason }
forward-start-failed = { $name } — { $reason }
forwards-start-failed = Не удалось запустить пробросы «{ $names }»
forwards-section =
    { $n ->
        [one] { $group } { $n }
        [few] { $group } { $n }
        [many] { $group } { $n }
       *[other] { $group } { $n }
    }
forwards-column-name = Имя
forwards-column-kind = Тип
forwards-column-listen = Адрес прослушивания
forwards-column-target = Адрес назначения
forwards-column-host = Хост
forwards-column-status = Статус
forward-invalid-port = Неверный порт прослушивания
forward-invalid-target-port = Неверный целевой порт
forward-invalid-target = Неверный целевой хост
forward-invalid-bind = Неверный адрес прослушивания
forward-invalid-host = Хост не выбран
forward-preview-local = Подключения к локальному адресу { $listen } идут через { $host } на { $target }
forward-preview-remote = Подключения к { $listen } на хосте { $host } идут на локальный адрес { $target }
forward-preview-dynamic = Подключения к локальному прокси SOCKS5 { $listen } выходят через { $host }

host-key-issue-stale = Сведения о ключе хоста устарели
host-key-no-action = Для этого ключа хоста нет действий
host-key-state-trusted = Доверенный
host-key-state-unknown = Неизвестный
host-key-state-mismatch = Не совпадает с известным ключом хоста
host-key-state-revoked = Отозвано
host-key-state-cert-authority = Только запись @cert-authority
host-key-state-file-missing = Файл { $file } отсутствует
host-key-state-file-unreadable = Не удалось прочитать { $file }
host-key-state-unparsed = В { $file } не удалось прочитать запись этого хоста
host-key-resolving = Проверка ключа хоста

ui-action-toggle-sidebar = Показать или скрыть боковую панель
ui-action-toggle-bottom-panel = Показать или скрыть нижнюю панель
ui-action-toggle-right-panel = Показать или скрыть правую панель
ui-action-zoom-in = Увеличить
ui-action-zoom-out = Уменьшить
ui-action-end-session = Завершить сеанс
ui-action-zoom-reset = Фактический размер
ui-action-terminal-zoom-in = Увеличить шрифт
ui-action-terminal-zoom-out = Уменьшить шрифт
ui-action-terminal-zoom-reset = Стандартный размер шрифта
ui-action-previous-prompt = К предыдущему приглашению
ui-action-next-prompt = К следующему приглашению
ui-action-new-local-terminal = Новый локальный терминал
ui-action-close-tab = Закрыть вкладку
ui-action-next-tab = Следующая вкладка
ui-action-previous-tab = Предыдущая вкладка
ui-action-find = Найти
ui-action-global-search = Поиск
ui-action-split-right = Разделить справа
ui-action-split-down = Разделить снизу
ui-action-expand-pane = Развернуть или восстановить панель
ui-action-close-pane = Закрыть панель
ui-action-move-pane-left = Переместить панель влево
ui-action-move-pane-right = Переместить панель вправо
ui-action-move-pane-up = Переместить панель вверх
ui-action-move-pane-down = Переместить панель вниз
ui-action-move-pane-to-new-tab = Перенести панель в новую вкладку
ui-action-focus-next-pane = Следующая панель
ui-action-focus-previous-pane = Предыдущая панель
ui-action-focus-command-bar = Перейти к командной строке
ui-action-settings = Настройки…
ui-action-lock = Заблокировать Rokan
ui-nav-more = Другие страницы
ui-nav-overview = Обзор
ui-nav-terminal = Терминал
ui-nav-transfers = Передачи
ui-nav-forwards = Проброс портов
ui-nav-containers = Контейнеры
ui-nav-manage = Управление
ui-nav-ai = AI
ui-nav-settings = Настройки
ui-settings-search = Поиск в настройках
ui-empty-overview = Нет хостов
ui-empty-terminal = Нет сеансов
ui-empty-terminal-hint = Подключитесь к хосту через обзор или поиск либо откройте локальный терминал
ui-in-progress = В работе
ui-failed = Ошибка
ui-state-succeeded = Готово
ui-menu-app-about = О Rokan
ui-menu-app-hide = Скрыть Rokan
ui-menu-app-hide-others = Скрыть остальные
ui-menu-app-show-all = Показать все
ui-menu-app-quit = Завершить Rokan
ui-menu-edit = Правка
ui-menu-view = Вид
ui-menu-window = Окно
ui-menu-undo = Отменить
ui-menu-redo = Повторить
ui-menu-cut = Вырезать
ui-menu-copy = Копировать
ui-menu-paste = Вставить
ui-menu-select-all = Выбрать всё
ui-menu-minimize = Свернуть
ui-window-maximize = Развернуть
ui-window-restore = Восстановить
ui-menu-zoom = Масштаб
ui-menu-bring-all-to-front = Все окна на передний план
ui-boot-starting = Запуск
ui-boot-denied-title = Rokan нужен доступ к связке ключей
    .windows = Rokan нужен доступ к диспетчеру учётных данных Windows
    .linux = Rokan нужен доступ к системной связке ключей
ui-boot-denied-note = При каждом запуске Rokan читает главный ключ из связки ключей macOS. Запрос доступа был отклонён или закрыт.
    .linux = Главный ключ хранится в системной связке ключей и считывается при каждом запуске. Запрос на разблокировку был отклонён или закрыт.
ui-boot-denied-retry = Нажмите «Повторить», чтобы снова увидеть запрос macOS.
    .linux = Нажмите «Повторить», чтобы система снова запросила разблокировку.
ui-boot-denied-allow = В запросе macOS введите пароль входа на Mac и нажмите «Разрешать всегда». До следующего обновления Rokan система больше не будет запрашивать доступ.
    .linux = Введите в запросе пароль связки ключей. Обычно он совпадает с паролем входа в этот компьютер.
ui-boot-waiting-note = При каждом запуске Rokan читает главный ключ из связки ключей macOS. После обновления Rokan система может снова запросить доступ.
    .windows = Главный ключ хранится в диспетчере учётных данных Windows и считывается при каждом запуске. Сейчас это занимает больше времени, чем обычно.
    .linux = Главный ключ хранится в системной связке ключей и считывается при каждом запуске. Если связка заблокирована, система запросит пароль.
ui-boot-unavailable-title = Не удалось прочитать связку ключей
    .windows = Не удалось прочитать диспетчер учётных данных Windows
    .linux = Не удаётся прочитать системную связку ключей
ui-boot-unavailable-note = Связка ключей macOS временно недоступна. Возможно, связка «Вход» заблокирована или возникла проблема с её файлом.
    .windows = Диспетчер учётных данных Windows временно недоступен.
    .linux = Главный ключ хранится в системной службе ключей, которая не запущена, не установлена или временно недоступна. Сохранённые данные не затронуты.
ui-boot-unavailable-unlock = Откройте «Связку ключей», разблокируйте связку «Вход» и нажмите «Повторить».
    .windows = Откройте диспетчер учётных данных, проверьте доступ к данным Windows и нажмите «Повторить».
    .linux = Если служба ключей была удалена, установите её снова: пакет gnome-keyring или KWallet в KDE. Затем нажмите «Повторить».
ui-boot-unavailable-restart = Если ошибка чтения сохраняется, перезагрузите Mac и снова откройте Rokan.
    .windows = Если ошибка чтения сохраняется, перезагрузите компьютер и снова откройте Rokan.
    .linux = Если прочитать связку по-прежнему не удаётся, выйдите из сеанса, войдите снова и откройте Rokan.
ui-boot-system-code =
    { $code ->
        [one] Код системы { $code }
        [few] Код системы { $code }
        [many] Код системы { $code }
       *[other] Код системы { $code }
    }
ui-boot-missing-title = Главный ключ не найден в связке ключей
    .windows = Главный ключ не найден в диспетчере учётных данных Windows
    .linux = Главный ключ не найден в системной связке ключей
ui-boot-missing-note = Без этого ключа Rokan не прочитает сохранённые пароли и закрытые ключи. Восстановите данные из резервной копии. Если её нет, сбросьте хранилище.
ui-boot-missing-restore = Для восстановления выберите экспортированный файл или облачную резервную копию.
ui-boot-missing-reset = При сбросе старое хранилище сохранится под другим именем, хосты и группы останутся. Пароли и закрытые ключи придётся ввести заново.
ui-boot-recover-note = Ключ восстановления вернёт сохранённые пароли и закрытые ключи, а главный ключ снова поместит в связку ключей.
    .windows = Ключ восстановления вернёт сохранённые пароли и закрытые ключи, а главный ключ снова поместит в диспетчер учётных данных Windows.
    .linux = Ключ восстановления вернёт сохранённые пароли и закрытые ключи, а главный ключ снова поместит в системную связку ключей.
ui-boot-repeat-password = Повторите новый пароль
ui-boot-password-title = Задайте пароль блокировки
ui-boot-password-note = На этом компьютере нет системной службы ключей, поэтому главный ключ хранится зашифрованным этим паролем. Он нужен при каждом запуске. Если его забыть, поможет только ключ восстановления.
ui-boot-password-set = Задать пароль
ui-boot-password-required = На этом компьютере нет системной службы ключей. Задайте новый пароль блокировки, которым будет зашифрован главный ключ.
ui-boot-reset = Сбросить…
ui-boot-running-title = Rokan уже запущен
ui-boot-running-note = Каталог данных занят другим экземпляром Rokan. Одновременно его может использовать только один экземпляр. Закройте другой и нажмите «Повторить».
ui-boot-restart-note = Смена главного ключа прервана. Перезапустите Rokan для завершения. Сохранённые данные для входа не затронуты.
ui-boot-failed-title = Не удалось запустить Rokan
ui-boot-failed-retry = Нажмите «Повторить».
ui-boot-failed-contact = Если Rokan по-прежнему не запускается, отправьте сообщение об ошибке выше на hello@rokan.dev.
ui-retry = Повторить
ui-quit = Выйти
ui-reset = Сбросить
ui-reset-confirm-title = Сбросить хранилище
ui-lock-title = Rokan заблокирован
ui-lock-password = Пароль блокировки
ui-lock-unlock = Разблокировать
ui-lock-forgot = Открыть ключом восстановления…
ui-lock-waiting-n =
    { $n ->
        [one] За время блокировки прервалось { $n } подключение. После разблокировки Rokan подключится снова.
        [few] За время блокировки прервались { $n } подключения. После разблокировки Rokan подключится снова.
        [many] За время блокировки прервалось { $n } подключений. После разблокировки Rokan подключится снова.
       *[other] За время блокировки прервалось { $n } подключений. После разблокировки Rokan подключится снова.
    }
ui-lock-reset-title = Сбросить пароль блокировки
ui-lock-recovery-words = Ключ восстановления (24 слова)
ui-lock-read-file = Прочитать из файла…
ui-lock-new-password = Новый пароль
ui-lock-repeat-password = Повторите новый пароль
ui-lock-reset = Сбросить пароль и разблокировать
ui-lock-back = Назад
ui-lock-password-empty = Введите новый пароль.
ui-lock-password-mismatch = Пароли не совпадают.
ui-settings-security = Безопасность
ui-security-password = Пароль блокировки
ui-security-password-set = Задать пароль…
ui-security-password-change = Изменить пароль…
ui-security-password-remove = Удалить пароль…
ui-security-set-title = Задать пароль блокировки
ui-security-change-title = Изменить пароль блокировки
ui-security-remove-title = Удалить пароль блокировки
ui-security-set-confirm = Задать пароль
ui-security-change-confirm = Изменить пароль
ui-security-remove-confirm = Удалить пароль
ui-security-current-password = Текущий пароль
ui-security-password-empty = Введите пароль.
ui-security-show-recovery-first = Сначала показать ключ восстановления…
ui-security-idle = Блокировка при бездействии
ui-security-idle-never = Никогда
ui-security-idle-minutes-n =
    { $n ->
        [one] Через { $n } минуту
        [few] Через { $n } минуты
        [many] Через { $n } минут
       *[other] Через { $n } минуты
    }
ui-security-sleep = Блокировать при переходе Mac в режим сна или блокировке экрана
    .windows = Блокировать при переходе компьютера в режим сна или блокировке экрана
    .linux = Блокировать при переходе компьютера в режим сна или блокировке экрана
ui-security-set-password-first = Нужен пароль блокировки
ui-security-recovery = Ключ восстановления
ui-security-recovery-saved = Копия создана
ui-security-recovery-unsaved = Копии пока нет
ui-security-recovery-show = Показать ключ…
ui-recovery-title = Ключ восстановления
ui-recovery-password = Для просмотра ключа восстановления введите пароль блокировки.
ui-recovery-reveal = Показать
ui-recovery-intro = Запишите эти 24 слова или сохраните их в файл и храните в безопасном месте. Они позволяют сбросить забытый пароль блокировки или вернуть данные для входа при потере главного ключа из связки ключей. Любой, кто знает эти слова, может прочитать сохранённые данные для входа.
    .windows = Запишите эти 24 слова или сохраните их в файл и храните в безопасном месте. Они позволяют сбросить забытый пароль блокировки или вернуть данные для входа при потере главного ключа из диспетчера учётных данных Windows. Любой, кто знает эти слова, может прочитать сохранённые данные для входа.
    .linux = Запишите эти 24 слова или сохраните их в файл и храните в безопасном месте. Они позволяют сбросить забытый пароль блокировки или вернуть данные для входа при потере главного ключа. Любой, кто знает эти слова, может прочитать сохранённые данные для входа.
ui-recovery-not-wallet = Это не сид-фраза криптокошелька.
ui-recovery-word-n =
    { $n ->
        [one] Слово № { $n }
        [few] Слово № { $n }
        [many] Слово № { $n }
       *[other] Слово № { $n }
    }
ui-recovery-qr = QR-код ключа восстановления
ui-recovery-save = Сохранить в файл…
ui-recovery-saved = Сохранение подтверждено
ui-recovery-close = Закрыть
ui-boot-recover = Восстановить доступ
ui-boot-recover-password = Новый пароль блокировки (необязательно)
ui-settings-import-backup = Импорт и резервные копии
ui-settings-layout = Расположение
ui-settings-layout-panels = Расположение панелей
ui-settings-layout-hint = Сохраняется отдельно для каждой страницы
ui-settings-layout-reset = Вернуть исходное расположение
ui-auto-collapse = Сворачивать панели в узких окнах
ui-security-lock-now = Заблокировать сейчас
ui-security-lock = Блокировка
ui-security-password-on = Включено
ui-security-password-kept = Включён. На этом компьютере нет системной службы ключей, и главный ключ хранится зашифрованным этим паролем, поэтому удалить его нельзя.
ui-security-password-off = Не задано
ui-security-auto-lock = Автоблокировка
ui-security-auto-lock-unavailable = Автоблокировка недоступна. Заблокируйте вручную.
ui-security-while-locked = При блокировке
ui-security-locked-work = Сеансы, проброс портов и передача файлов
ui-security-locked-work-hint = Скрыть содержимое
ui-security-locked-work-state = Продолжать работу
ui-security-locked-notices = Содержимое уведомлений
ui-security-locked-notices-state = Скрыто
ui-backup-export = Экспорт резервной копии
ui-backup-export-hint = Хосты, ключи, данные для входа, записи о доверии к хостам, история команд и настройки сохраняются в одном зашифрованном файле.
ui-backup-export-open = Экспортировать копию…
ui-backup-export-title = Экспорт резервной копии
ui-backup-export-note = Файл можно открыть только в Rokan на этом компьютере или с текущим ключом восстановления. На другом компьютере без ключа его открыть нельзя.
ui-backup-export-password = Для экспорта копии введите пароль блокировки.
ui-backup-export-confirm = Экспортировать…
ui-backup-exported = Резервная копия сохранена.
ui-backup-restore = Восстановление из копии
ui-backup-restore-open = Восстановить из файла…
ui-backup-restore-title = Восстановление из копии
ui-backup-checking = Проверка копии…
ui-backup-restore-password = Копия создана в Rokan на этом компьютере. Чтобы открыть её, введите пароль блокировки.
ui-backup-restore-words = Копия создана с другим ключом восстановления. Введите этот ключ, чтобы открыть её.
ui-backup-created = Копия создана { $time }. Rokan отключит все сеансы и закроется. Снова откройте Rokan для завершения восстановления.
ui-backup-restore-archive = Архив текущих данных останется в папке данных.
ui-backup-restore-archive-key = Открыть архив можно только с его собственным ключом восстановления.
ui-backup-restore-no-password = После восстановления пароль блокировки будет снят. Его можно задать заново.
ui-backup-restore-locked = Rokan откроется заблокированным. Введите текущий пароль блокировки.
ui-backup-restore-confirm = Восстановить
ui-backup-pending-title = Всё готово к восстановлению
ui-backup-pending-note = Перезапустите Rokan для завершения восстановления. Все подключения будут разорваны.
ui-backup-pending-cancel = Отменить восстановление
ui-backup-pending-quit = Завершить Rokan
ui-notice-locked-title = Rokan
ui-notice-locked-body = 1 новое уведомление
ui-notice-transfers-done =
    { $done ->
        [one] Завершено { $done }
        [few] Завершено { $done }
        [many] Завершено { $done }
       *[other] Завершено { $done }
    }
ui-notice-transfers-done-failed =
    { $done ->
        [one] Завершено { $done }, ошибок { $failed }
        [few] Завершено { $done }, ошибок { $failed }
        [many] Завершено { $done }, ошибок { $failed }
       *[other] Завершено { $done }, ошибок { $failed }
    }
ui-diagnostics = Диагностика
ui-log-verbose = Подробный журнал
ui-log-verbose-hint = Записывает подробности протокола для воспроизведения проблемы. Отключается при следующем запуске.
ui-log-title = Журнал диагностики
ui-log-hint = Пароли, ключи и содержимое терминала никогда не записываются
ui-log-export = Экспортировать журнал…
ui-log-export-title = Экспорт журнала диагностики
ui-log-export-confirm = Экспортировать
ui-log-redact = Скрыть имена хостов, адреса и имена пользователей
ui-log-redact-hint = В файле могут остаться другие доменные имена. Проверьте его перед отправкой.
ui-log-active = Включён подробный журнал
ui-transfer-notice = Передачи завершены
ui-cancel = Отмена
ui-continue = Продолжить
ui-welcome-title = Rokan
ui-welcome-subtitle = Первый запуск · Настройки можно изменить позже
ui-welcome-scale = Размер интерфейса
ui-welcome-scale-hint = Шрифт терминала меняется отдельно · ⌘+ / ⌘−
    .windows = Шрифт терминала меняется отдельно · Ctrl+= / Ctrl+−
    .linux = Шрифт терминала меняется отдельно · Ctrl+= / Ctrl+−
ui-welcome-scale-default =
    { $percent ->
        [one] { $percent } · По умолчанию
        [few] { $percent } · По умолчанию
        [many] { $percent } · По умолчанию
       *[other] { $percent } · По умолчанию
    }
ui-welcome-import-hint = Необязательно
ui-welcome-import-ssh = Конфигурация OpenSSH
ui-welcome-import-none = Не найдено
ui-welcome-import-open = Импортировать…
ui-welcome-import-source = Импортировать { $source }…
ui-welcome-start = Начать
ui-language = Язык
ui-language-system = Как в системе
ui-ui-scale = Масштаб интерфейса
ui-sample-host = prod-web-01
ui-settings-general = Основные
ui-settings-immediate = Изменения применяются сразу
ui-settings-appearance = Внешний вид
ui-settings-terminal = Терминал
ui-settings-monitor = Мониторинг
ui-settings-shortcuts = Сочетания клавиш
ui-settings-file-opener = Открывать удалённые файлы
ui-settings-file-opener-built-in = Встроенный редактор
ui-settings-file-opener-external = Внешний редактор
ui-settings-editor = Внешний редактор
ui-settings-editor-hint = Открывает удалённые файлы из панели файлов. По умолчанию используется системный текстовый редактор.
    .windows = Удалённые файлы открываются в выбранном редакторе или связанном приложении. Если связи нет, используется Блокнот.
ui-settings-editor-default = Системный редактор
ui-settings-editor-choose = Выбрать…
ui-settings-editor-reset = По умолчанию
ui-settings-auto-connect = Подключаться при запуске
ui-settings-auto-connect-hint = После запуска подключаться в фоне к хостам с агентом Rokan, не открывая терминал.
ui-settings-launch = Последние терминалы
ui-settings-launch-none = Не восстанавливать
ui-settings-launch-restore = Восстановить
ui-settings-launch-at-login = Запускать Rokan при входе в систему
ui-settings-launch-at-login-hint = При входе в Windows запускать Rokan в фоновом режиме, не открывая главное окно.
    .linux = При входе в систему Rokan запускается в фоне, виден только значок в трее. Если системного трея нет, главное окно открывается как обычно.
ui-theme = Тема
ui-theme-invalid = Ошибка
ui-ui-scale-hint = Шрифт терминала не меняется
ui-density = Плотность списка
ui-density-compact = Компактная
ui-density-standard = Стандартная
ui-theme-hint = Поддерживаются файлы тем
ui-ui-font = Шрифт интерфейса
ui-ui-font-system = Системный
ui-reduce-motion = Уменьшение движения
ui-reduce-motion-hint = Отключает анимацию переходов и загрузки
ui-reduce-motion-system = Как в системе
ui-reduce-motion-on = Включить
ui-reduce-motion-off = Отключить
ui-settings-font = Шрифт
ui-settings-behavior = Ввод и буфер обмена
ui-terminal-font = Шрифт терминала
ui-terminal-font-hint = Системные шрифты для китайского, японского и корейского
ui-terminal-font-size = Размер шрифта терминала
ui-terminal-copy = Копировать
ui-terminal-paste = Вставить
ui-terminal-uploading = Отправка на хост…
ui-terminal-uploaded = Файл отправлен. Терминал изменился, поэтому путь не вставлен.
ui-terminal-insert-path = Вставить путь
ui-link-confirm-title = Открыть ссылку
ui-link-open = Открыть
ui-scrollback = Строк в буфере прокрутки
ui-osc52-write = Удалённая запись в буфер обмена
ui-option-as-meta = Option как клавиша Meta
    .windows = Alt как клавиша Meta
    .linux = Alt как клавиша Meta
ui-shortcut-action = Действие
ui-shortcut-none = Нет
ui-shortcut-recording = Нажмите сочетание клавиш
ui-shortcut-conflict = { $key } конфликтует с «{ $actions }»
ui-shortcut-system = Система или другая программа может перехватить сочетание
ui-shortcut-replace = Заменить
ui-shortcut-reset = Сбросить
ui-shortcut-reset-all = Сбросить всё
ui-local-terminal = Локальный терминал
ui-notifications = Уведомления
ui-notifications-unread =
    { $n ->
        [one] Непрочитанных { $n }
        [few] Непрочитанных { $n }
        [many] Непрочитанных { $n }
       *[other] Непрочитанных { $n }
    }
ui-status-connected =
    { $n ->
        [one] Подключено { $n } / { $total }
        [few] Подключено { $n } / { $total }
        [many] Подключено { $n } / { $total }
       *[other] Подключено { $n } / { $total }
    }
ui-status-sessions =
    { $n ->
        [one] Сеансов { $n }
        [few] Сеансов { $n }
        [many] Сеансов { $n }
       *[other] Сеансов { $n }
    }
ui-status-forwards =
    { $n ->
        [one] Пробросов { $n }
        [few] Пробросов { $n }
        [many] Пробросов { $n }
       *[other] Пробросов { $n }
    }
ui-status-transfers =
    { $down ->
        [one] Скачивание { $down } · Отправка { $up }
        [few] Скачивание { $down } · Отправка { $up }
        [many] Скачивание { $down } · Отправка { $up }
       *[other] Скачивание { $down } · Отправка { $up }
    }
ui-status-transfers-speed =
    { $down ->
        [one] Скачивание { $down } · Отправка { $up } · { $speed }
        [few] Скачивание { $down } · Отправка { $up } · { $speed }
        [many] Скачивание { $down } · Отправка { $up } · { $speed }
       *[other] Скачивание { $down } · Отправка { $up } · { $speed }
    }
ui-close-tab = Закрыть вкладку
ui-duplicate-session = Дублировать сеанс
ui-action-sync-input = Синхронизация ввода
ui-sync-input-help = До остановки синхронизации ввод в любом принимающем терминале, включая пароли, и команды из командной строки передаются во все выбранные сеансы.
ui-sync-receiving =
    { $n ->
        [0] Синхронный ввод получает только этот терминал
        [one] Синхронный ввод получает этот терминал и ещё { $n } терминал
        [few] Синхронный ввод получает этот терминал и ещё { $n } терминала
        [many] Синхронный ввод получает этот терминал и ещё { $n } терминалов
       *[other] Синхронный ввод получает этот терминал и ещё { $n } терминалов
    }
ui-sync-not-receiving = Этот терминал не получает синхронный ввод
ui-sync-exclude = Исключить
ui-sync-include = Включить
ui-sync-tab = получает синхронный ввод
ui-action-command-bar = Командная строка
ui-command-bar-placeholder = Введите команду
ui-command-bar-placeholder-all =
    { $n ->
        [one] Введите команду и нажмите Return для отправки в { $n } терминал
        [few] Введите команду и нажмите Return для отправки в { $n } терминала
        [many] Введите команду и нажмите Return для отправки в { $n } терминалов
       *[other] Введите команду и нажмите Return для отправки в { $n } терминалов
    }
    .windows =
        { $n ->
            [one] Введите команду и нажмите Enter для отправки в { $n } терминал
            [few] Введите команду и нажмите Enter для отправки в { $n } терминала
            [many] Введите команду и нажмите Enter для отправки в { $n } терминалов
           *[other] Введите команду и нажмите Enter для отправки в { $n } терминалов
        }
    .linux =
        { $n ->
            [one] Введите команду и нажмите Enter для отправки в { $n } терминал
            [few] Введите команду и нажмите Enter для отправки в { $n } терминала
            [many] Введите команду и нажмите Enter для отправки в { $n } терминалов
           *[other] Введите команду и нажмите Enter для отправки в { $n } терминалов
        }
ui-command-bar-hint = Строка вставляется в позицию ввода, затем отправляется Return. Строки с начальным пробелом в истории не сохраняются.
    .windows = Строка вставляется в позицию ввода, затем отправляется Enter. Строки с начальным пробелом в истории не сохраняются.
    .linux = Строка вставляется в позицию ввода, затем отправляется Enter. Строки с начальным пробелом в истории не сохраняются.
ui-command-none-sent = Нет подключённых терминалов для отправки
ui-command-sent-partial =
    { $n ->
        [one] Строку получил только { $n } терминал
        [few] Строку получили только { $n } терминала
        [many] Строку получили только { $n } терминалов
       *[other] Строку получили только { $n } терминалов
    }
ui-command-history = История команд
ui-command-history-count =
    { $n ->
        [one] { $n }
        [few] { $n }
        [many] { $n }
       *[other] { $n }
    }
ui-command-history-empty = Здесь сохраняются строки, отправленные из командной строки.
ui-command-history-clear = Очистить историю
ui-command-history-clear-confirm = Удалить всю историю команд? Отменить это действие нельзя.
ui-session-succeeded = Команда выполнена
ui-session-failed = Ошибка команды
ui-session-ended = Команда завершена
ui-session-interrupted = Связь прервана
ui-session-kept-help = Агент Rokan на хосте сохраняет сеанс после закрытия вкладки. При повторном подключении к хосту сеанс возобновится.
ui-reconnect = Переподключиться
ui-close-pane = Закрыть панель
ui-all-sessions = Все сеансы
ui-all-sessions-position =
    { $tab ->
        [one] Вкладка { $tab }, панель { $pane }
        [few] Вкладка { $tab }, панель { $pane }
        [many] Вкладка { $tab }, панель { $pane }
       *[other] Вкладка { $tab }, панель { $pane }
    }
ui-split = Разделить
ui-split-new = Разделить панель
ui-split-left = Разделить слева
ui-split-right = Разделить справа
ui-split-up = Разделить сверху
ui-split-down = Разделить снизу
ui-expand-pane = Развернуть панель
ui-restore-pane = Восстановить панель
ui-split-move = Переместить панель
ui-pane-move-left = Влево
ui-pane-move-right = Вправо
ui-pane-move-up = Вверх
ui-pane-move-down = Вниз
ui-pane-move-new-tab = В новую вкладку
ui-duplicate-split = Дублировать в панели
ui-keep-session = Сохранять сеанс
ui-keep-on = Вкл.
ui-keep-off = Выкл.
ui-keep-off-help = При разрыве соединения или закрытии вкладки выполняемые команды прерываются. Сохранение сеанса можно включить в настройках хоста.
ui-pane-bell-minutes =
    { $n ->
        [one] Звонок · { $n } мин назад
        [few] Звонок · { $n } мин назад
        [many] Звонок · { $n } мин назад
       *[other] Звонок · { $n } мин назад
    }
ui-pane-bell-hours =
    { $n ->
        [one] Звонок · { $n } ч назад
        [few] Звонок · { $n } ч назад
        [many] Звонок · { $n } ч назад
       *[other] Звонок · { $n } ч назад
    }
ui-pane-bell-days =
    { $n ->
        [one] Звонок · { $n } дн. назад
        [few] Звонок · { $n } дн. назад
        [many] Звонок · { $n } дн. назад
       *[other] Звонок · { $n } дн. назад
    }
ui-search-placeholder = Поиск (регулярное выражение)
ui-search-invalid = Неверный шаблон
ui-search-no-match = Совпадений нет
ui-search-previous = Предыдущее совпадение
ui-search-next = Следующее совпадение
ui-close-search = Закрыть поиск
ui-sidebar-filter = Фильтр хостов
ui-session-switch = Переключиться на этот сеанс
ui-sidebar-sessions = Текущие сеансы
ui-sidebar-count =
    { $n ->
        [one] { $n }
        [few] { $n }
        [many] { $n }
       *[other] { $n }
    }
ui-sidebar-disk =
    { $percent ->
        [one] Диск { $percent }
        [few] Диск { $percent }
        [many] Диск { $percent }
       *[other] Диск { $percent }
    }
ui-sidebar-cpu =
    { $percent ->
        [one] CPU { $percent }
        [few] CPU { $percent }
        [many] CPU { $percent }
       *[other] CPU { $percent }
    }
ui-scope-all = Все хосты
ui-scope-favorites = Избранное
ui-scope-recent = Недавние
ui-sidebar-groups = Группы
ui-sidebar-tags = Метки
ui-splitter = Изменить размер
ui-panel-left = Боковая панель
ui-panel-bottom = Нижняя панель
ui-panel-right = Сведения
ui-panel-expanded = { $edge }, развёрнуто
ui-panel-collapsed = { $edge }, свёрнуто
ui-panel-unavailable = { $edge }, недоступно на этой странице
ui-state-ok = Норма
ui-state-warn = Предупреждение
ui-dock-collapse = Свернуть панель
ui-dock-expand = Раскрыть панель
ui-dock-maximize = Развернуть панель
ui-dock-restore = Восстановить панель
ui-dock-move-leading = Перенести влево
ui-dock-move-bottom = Перенести вниз
ui-dock-move-trailing = Перенести вправо
ui-panel-activity = События
ui-activity-all = Все
ui-activity-alerts-only = Оповещения
ui-activity-empty = Событий нет
ui-activity-no-alerts = Оповещений нет
ui-activity-view-session = Открыть сеанс
ui-panel-overview-bottom = События и передачи
ui-session-age-minutes =
    { $n ->
        [one] { $n } мин
        [few] { $n } мин
        [many] { $n } мин
       *[other] { $n } мин
    }
ui-session-age-hours =
    { $n ->
        [one] { $n } ч
        [few] { $n } ч
        [many] { $n } ч
       *[other] { $n } ч
    }
ui-session-age-days =
    { $n ->
        [one] { $n } дн.
        [few] { $n } дн.
        [many] { $n } дн.
       *[other] { $n } дн.
    }
ui-transfer-download-from = Скачать с { $host }
ui-transfer-upload-to = Отправить на { $host }
ui-transfer-done-at = { $size } · Завершено { $time }
ui-panel-hosts = Хосты
ui-panel-filter = Фильтр
ui-panel-hosts-count =
    { $n ->
        [one] Хостов { $n }
        [few] Хостов { $n }
        [many] Хостов { $n }
       *[other] Хостов { $n }
    }
ui-panel-files = Файлы
ui-panel-monitor = Мониторинг
monitor-shared-memory = Общая память { $size }
ui-monitor-none = Сеанс не выбран
ui-monitor-local = Локальный мониторинг
ui-monitor-local-hint = Показатели считываются каждую секунду, пока открыт локальный терминал и видно окно. Сбор приостанавливается, если окно свёрнуто или полностью перекрыто.
ui-monitor-local-off = Локальный мониторинг отключён
ui-monitor-local-off-hint = При включении данные собираются раз в секунду, пока открыт локальный терминал и видно окно. Сбор приостанавливается, если окно свёрнуто или полностью перекрыто.
ui-monitor-collection = Сбор данных
ui-monitor-gpu = GPU
ui-monitor-gpu-max = Пик { $value }
ui-monitor-gpu-count =
    { $n ->
        [one] GPU { $n }
        [few] GPU { $n }
        [many] GPU { $n }
       *[other] GPU { $n }
    }
ui-system-config = Конфигурация
ui-system-cores = Ядра
monitor-info-arm-cores =
    { $count ->
        [one] { $count } · Производительных { $performance } + энергоэффективных { $efficiency }
        [few] { $count } · Производительных { $performance } + энергоэффективных { $efficiency }
        [many] { $count } · Производительных { $performance } + энергоэффективных { $efficiency }
       *[other] { $count } · Производительных { $performance } + энергоэффективных { $efficiency }
    }
ui-system-physical =
    { $count ->
        [one] Физических { $count }
        [few] Физических { $count }
        [many] Физических { $count }
       *[other] Физических { $count }
    }
ui-system-logical =
    { $count ->
        [one] Логических { $count }
        [few] Логических { $count }
        [many] Логических { $count }
       *[other] Логических { $count }
    }
ui-system-instructions = Набор инструкций
ui-system-collected = Собрано { $time }
ui-system-refresh = Собрать конфигурацию заново
ui-system-local = Этот Mac
    .windows = Этот компьютер
    .linux = Этот компьютер
ui-system-host = Хост
ui-system-runtime = Работа
ui-system-disk = Накопители
ui-system-shell = Оболочка
ui-monitor-off = Мониторинг ресурсов отключён
ui-monitor-enable = Включить
ui-monitor-waiting = Появится после подключения
ui-monitor-range-live = 3 мин
ui-monitor-range-hour = 1 ч
ui-monitor-range-day = 1 дн.
ui-monitor-cpu = CPU
ui-monitor-load = Нагрузка
ui-monitor-core =
    { $n ->
        [one] Ядро { $n }
        [few] Ядро { $n }
        [many] Ядро { $n }
       *[other] Ядро { $n }
    }
ui-monitor-memory = Память
ui-monitor-swap = Подкачка
ui-monitor-network = Сеть
ui-monitor-down = Вх.
ui-monitor-up = Исх.
ui-monitor-io = I/O
ui-monitor-read = Чт.
ui-monitor-write = Зап.
ui-monitor-disks = Диски
ui-monitor-available = Свободно
ui-monitor-high = Повышено
ui-monitor-alert = Тревога
ui-monitor-enabled = Мониторинг ресурсов
ui-monitor-enabled-hint = Периодически считывает показатели CPU, памяти, GPU, сети и дисков подключённых хостов
ui-desktop-refresh = Интервал обновления рабочего стола в обзоре
ui-monitor-cpu-limit = Порог загрузки CPU
ui-monitor-memory-limit = Порог использования памяти
ui-monitor-disk-limit = Порог заполнения диска
ui-monitor-limit-hint = 0 отключает
ui-prompt-sudo-password = Пароль sudo
ui-agent-install = Установить
ui-agent-authorize = Разрешить
ui-agent-uninstall = Удалить агент
ui-copy-command = Копировать команду
ui-processes-end = Завершить процесс
ui-processes-kill = Завершить принудительно
ui-processes-unknown = Нет ответа. Сигнал мог быть отправлен
ui-panel-processes = Процессы
ui-processes-filter = Фильтр процессов
ui-processes-count =
    { $n ->
        [one] Процессов { $n }
        [few] Процессов { $n }
        [many] Процессов { $n }
       *[other] Процессов { $n }
    }
ui-processes-order-held = Порядок фиксирован, пока выбрана строка
ui-processes-empty = Нет подходящих процессов
ui-files-up = Родительская папка
ui-files-path = Путь
ui-files-follow = Следовать за терминалом
ui-files-follow-unreported = Сеанс не сообщил текущий каталог. Для отслеживания нужна интеграция с оболочкой.
ui-files-follow-enable-title = Включить интеграцию с оболочкой?
ui-files-follow-enable-note = Сеанс не сообщил текущий каталог, поэтому панель файлов не может следовать за ним. После включения новые терминалы этого хоста будут сообщать каталог. Поддерживаются bash, zsh и fish.
ui-files-follow-silent = Интеграция с оболочкой включена, но этот сеанс не сообщил каталог. Она действует в новых терминалах; поддерживаются bash, zsh и fish.
ui-files-follow-windows = Терминалы хостов Windows не сообщают текущий каталог, поэтому панель файлов не может следовать за ними.
ui-files-filter = Фильтр
ui-files-refresh = Обновить
ui-files-show-hidden = Показать скрытые файлы
ui-files-no-session = Здесь отображаются файлы активного сеанса SSH.
ui-files-offline = Нет подключения
ui-files-empty = Пустая папка
ui-files-no-match = Нет совпадений
ui-files-kind-folder = Папка
ui-files-kind-file = Файл
ui-files-kind-link = Ссылка
ui-files-kind-other = Специальный файл
ui-files-action-open = Открыть
ui-files-action-open-external = Открыть во внешнем редакторе
ui-files-action-open-built-in = Открыть во встроенном редакторе
ui-files-action-rename = Переименовать
ui-files-new-folder = Новая папка
ui-files-upload-files = Файлы…
ui-files-upload-folder = Папка…
ui-files-upload = Отправить…
ui-files-download = Скачивание
ui-files-edit = Правка
ui-files-download-none = Выберите объекты для скачивания
ui-files-name = Имя
ui-files-delete-confirm = Удалить выбранные объекты?
ui-files-delete-count =
    { $n ->
        [one] { $n } объект
        [few] { $n } объекта
        [many] { $n } объектов
       *[other] { $n } объекта
    }
ui-files-delete-note = Папки будут удалены со всем содержимым. Отменить это действие нельзя.
ui-files-editor-failed = Не удалось открыть редактор
ui-files-copy-path = Копировать путь
ui-files-move = Переместить в…
ui-files-move-to = Папка назначения
ui-files-move-action = Переместить
ui-files-permissions = Права доступа…
ui-files-mode-title = Права
ui-files-mode-octal-invalid = Три цифры от 0 до 7
ui-files-mode-owner = Владелец
ui-files-mode-group = Группа
ui-files-mode-others = Прочие
ui-files-mode-read = Чтение
ui-files-mode-write = Запись
ui-files-mode-execute = Запуск
ui-files-mode-octal = Восьмеричный код
ui-files-mode-apply = Применить
ui-transfers-download = Скачивание
ui-transfers-upload = Отправка
ui-transfers-action-pause = Приостановить
ui-transfers-action-resume = Продолжить
ui-transfers-action-prioritize = В начало очереди
ui-transfers-action-retry = Повторить
ui-transfers-action-remove = Убрать
ui-transfers-action-reveal = Показать в Finder
    .windows = Показать в проводнике
    .linux = Показать в файловом менеджере
ui-transfers-action-copy-path = Копировать удалённый путь
ui-transfers-running-count =
    { $n ->
        [one] В работе { $n }
        [few] В работе { $n }
        [many] В работе { $n }
       *[other] В работе { $n }
    }
ui-transfers-parallel = Параллельно
ui-transfers-parallel-n =
    { $n ->
        [one] Одновременных передач { $n }
        [few] Одновременных передач { $n }
        [many] Одновременных передач { $n }
       *[other] Одновременных передач { $n }
    }
ui-transfers-rate = Лимит скорости
ui-transfers-rate-none = Без ограничения
ui-transfers-rate-n =
    { $n ->
        [one] До { $n } МБ/с
        [few] До { $n } МБ/с
        [many] До { $n } МБ/с
       *[other] До { $n } МБ/с
    }
ui-transfers-conflict = Существующие файлы
ui-transfers-conflict-ask = Спрашивать
ui-transfers-conflict-overwrite = Заменить
ui-transfers-conflict-skip = Пропустить
ui-transfers-pause-all = Приостановить все
ui-transfers-resume-all = Продолжить все
ui-transfers-clear-finished = Очистить завершённые
ui-transfers-remaining = В очереди
ui-transfers-scope-all = Все
ui-transfers-scope-running = В работе
ui-transfers-scope-queued = Ожидание
ui-transfers-scope-done = Завершено
ui-transfers-scope-failed = Ошибка
ui-transfers-direction = Направление
ui-transfers-hosts = Хосты
ui-transfers-empty = Нет передач
ui-transfers-no-match = Нет подходящих передач
ui-transfers-detail = Сведения
ui-transfers-remote-directory = Удалённый каталог
ui-transfers-local-directory = Локальный каталог
ui-transfers-files = Файлы
ui-transfers-started = Начало
ui-transfers-finish = Ожидаемое завершение
ui-transfers-speed-history = Скорость за минуту
ui-transfers-speed-current = Сейчас { $speed }
ui-transfers-speed-average = В среднем { $speed }
ui-transfers-same-host = Другие передачи хоста
ui-transfers-protocol = Протокол
ui-transfers-protocol-sftp = SFTP
ui-transfers-resume = Дозагрузка
ui-transfers-resume-supported = Поддерживается
ui-transfers-check = Проверка
ui-transfers-check-size = Сверка размера
ui-transfers-check-sha256 = Размер · SHA-256
ui-transfers-after = По завершении
ui-transfers-notify = Уведомление
ui-transfers-skipped = Пропущено
ui-transfers-failures = Файлы с ошибками
ui-transfers-conflict-changed = Файл на хосте мог измениться
ui-transfers-conflict-existing = Существующий файл
ui-transfers-conflict-incoming = Отправляемый файл
ui-transfers-conflict-rest = Применить к остальным конфликтам этой передачи
ui-transfers-conflict-more =
    { $n ->
        [one] Ещё в очереди { $n }
        [few] Ещё в очереди { $n }
        [many] Ещё в очереди { $n }
       *[other] Ещё в очереди { $n }
    }
ui-quit-busy-title = Завершить Rokan?
ui-group-new = Новая группа
ui-group-rename = Переименовать
ui-group-delete = Удалить группу
ui-group-delete-confirm = Удалить эту группу?
ui-delete = Удалить
ui-global-search-placeholder = Хосты, команды, файлы
ui-search-empty = Нет совпадений
ui-search-hosts = Хосты
ui-search-commands = История команд
ui-search-files = Файлы подключённых хостов
ui-host-new = Новый хост
ui-host-import = Импортировать
ui-columns = Столбцы
ui-columns-grouped = По группам
ui-columns-reset = Сбросить столбцы
ui-more = Ещё
ui-hosts-filter-alerting = Оповещения
ui-hosts-refresh = Обновить
ui-hosts-list = Список
ui-hosts-matrix = Матрица
ui-hosts-topology = Топология
ui-host-last-connected = Последнее подключение { $when }
ui-group-collapse = Свернуть группу
ui-group-expand = Развернуть группу
ui-hosts-no-match = Нет подходящих хостов
ui-hosts-no-match-note = В «{ $filter }» нет хостов, в имени которых есть «{ $query }».
ui-host-status-connected = Подключено
ui-host-status-idle = Нет подключения
ui-host-status-sessions =
    { $n ->
        [one] Подключено · { $n } сеанс
        [few] Подключено · { $n } сеанса
        [many] Подключено · { $n } сеансов
       *[other] Подключено · { $n } сеанса
    }
ui-host-sessions-n =
    { $n ->
        [one] Сеансов { $n }
        [few] Сеансов { $n }
        [many] Сеансов { $n }
       *[other] Сеансов { $n }
    }
ui-host-delete-confirm = Удалить «{ $name }»?
ui-host-action-connect = Войти
ui-host-action-edit = Правка
ui-host-action-duplicate = Дублировать
ui-host-action-favorite = В избранное
ui-host-action-unfavorite = Убрать из избранного
ui-host-action-pin = Закрепить в строке меню
    .windows = Закрепить в системном трее
    .linux = Закрепить в системном трее
ui-host-action-unpin = Открепить от строки меню
    .windows = Убрать из системного трея
    .linux = Убрать из системного трея
ui-host-action-copy-address = Копировать адрес
ui-host-action-move = Переместить в группу
ui-host-action-delete = Удалить
ui-host-action-disconnect = Отключиться
ui-host-action-forward = Порт
ui-host-action-forward-to = Проброс на другой хост…
ui-host-detail = Сведения о хосте
ui-host-detail-cpu =
    { $n ->
        [one] { $n } ядро
        [few] { $n } ядра
        [many] { $n } ядер
       *[other] { $n } ядра
    }
ui-host-detail-kernel = Ядро
ui-host-detail-jump = Промежуточный хост
ui-host-detail-jump-none = Нет
ui-group-none = Без группы
ui-editor-title-new = Новый хост
ui-editor-title-edit = Изменить хост
ui-editor-section-basic = Основное
ui-editor-section-auth = Способ входа
ui-editor-section-network = Сеть
ui-editor-section-session = Сеанс
ui-editor-section-hostkeys = Проверка хоста
ui-editor-section-deployments = Установка ключей
ui-editor-section-forwards = Проброс портов
ui-editor-forwards-note = Изменения сохраняются сразу
ui-editor-forwards-none = Нет правил проброса
ui-editor-forwards-after-save = Доступно после сохранения хоста
ui-editor-forwards-add = Добавить проброс
ui-editor-name = Имя
ui-editor-group = Группа
ui-editor-group-none = Без группы
ui-editor-host = Адрес хоста
ui-editor-port = Порт
ui-editor-user = Имя пользователя
ui-editor-tags = Метки
ui-editor-notes = Заметки
ui-editor-auth-add = Добавить способ входа
ui-auth-password = Пароль
ui-auth-agent = Локальный ssh-agent
ui-auth-agent-path = Сокет локального ssh-agent
ui-auth-keyboard = Интерактивный ввод
ui-editor-password-saved = Сохранено
ui-editor-password-clear = Удалить сохранённый пароль
ui-editor-password-cleared = Сохранённый пароль будет удалён
ui-editor-proxy-password-cleared = Сохранённый пароль прокси будет удалён
ui-editor-jump = Через хост
ui-editor-jump-add = Добавить промежуточный хост
ui-editor-proxy = Прокси
ui-editor-proxy-host = Адрес прокси
ui-editor-connection = Подключение
ui-editor-hostkeys-none = Нет ключей хостов
ui-editor-deployments-none = Нет развёртываний
ui-editor-keepalive = Интервал keepalive
ui-editor-encoding = Кодировка
ui-editor-startup = Команда запуска
ui-editor-forward-agent = Проброс локального ssh-agent
ui-editor-forward-agent-note = При подключении хост может использовать ключи локального ssh-agent
ui-editor-shell-integration = Интеграция с оболочкой
ui-editor-shell-integration-note = Скрипт Rokan запускает оболочку на хосте, чтобы терминал знал текущий каталог и границы команд. Поддерживаются bash, zsh и fish. Отключите, если сеанс сразу завершается.
ui-editor-keep = Сохранение сеанса
ui-editor-keep-help = Агент Rokan на хосте сохраняет сеансы терминала при закрытии вкладок, выходе и обрыве связи. При следующем подключении они возобновятся.
ui-editor-test = Тест
ui-close = Закрыть
ui-editor-mode = Режим редактирования
ui-editor-mode-simple = Основной
ui-editor-mode-advanced = Расширенный
ui-editor-host-note = Вставьте user@host:port
ui-editor-address-password = Введите пароль в разделе аутентификации, отдельно от адреса
ui-editor-address-user = Перед @ нет имени пользователя
ui-editor-address-port = Порт должен быть числом
ui-editor-address-host = Скобки и дополнительные двоеточия допустимы только для IPv6
ui-editor-name-note = По умолчанию используется адрес хоста
ui-editor-password-note = Сохраняется в хранилище
ui-editor-auth-key = Ключ SSH
ui-editor-keys-none = Нет ключей
ui-editor-auth-advanced = Открыть в расширенном режиме
ui-editor-clear-confirm = Удалить сохранённые пароли и сохранить изменения?
ui-editor-test-ok = Проверка пройдена
ui-proxy-none = Не использовать
ui-move-up = Вверх
ui-move-down = Вниз
ui-move-left = Влево
ui-move-right = Вправо
ui-remove = Убрать
ui-move-up-named = Переместить «{ $name }» вверх
ui-move-down-named = Переместить «{ $name }» вниз
ui-remove-named = Убрать «{ $name }»
ui-list-position =
    { $index ->
        [one] { $index } из { $count }
        [few] { $index } из { $count }
        [many] { $index } из { $count }
       *[other] { $index } из { $count }
    }
ui-save = Сохранить
ui-save-connect = Сохранить и войти
ui-discard-confirm = Отменить изменения?
ui-discard = Не сохранять
ui-keep-editing = Продолжить правку
ui-hostkey-remove-confirm = Удалить этот ключ хоста?
ui-deploy-resume = Продолжить
ui-deploy-verify = Проверить
ui-deploy-redeploy = Развернуть заново
ui-deploy-revoke = Отозвать
ui-deploy-revoke-resume = Продолжить отзыв
ui-deploy-revoke-confirm = Отозвать развёрнутый ключ?
ui-deploy-revoke-manual = Подтвердить отзыв вручную?
ui-delete-revoke-title = Отозвать перед удалением?
ui-delete-revoke-then-delete = Отозвать и удалить
ui-delete-revoke-local-only = Удалить только локальные записи
ui-delete-revoke-keeps = При удалении только локальных записей открытые ключи останутся на хостах
ui-delete-revoke-unavailable = Автоматический отзыв недоступен. Проверьте открытые ключи на хостах вручную.
ui-delete-revoke-cancelled = Отзыв отменён. Локальные записи и ключи сохранены.
ui-delete-revoke-done = Отозвано
ui-delete-revoke-remaining = Не отозвано
ui-import-title = Импорт хостов
ui-import-read-only = Исходные файлы не изменятся
ui-import-source = Источник
ui-import-source-ssh = SSH
ui-import-source-csv = CSV
ui-import-choose = Выбрать путь…
ui-import-overwrite = Перезаписать
ui-import-create-n =
    { $n ->
        [one] Новых { $n }
        [few] Новых { $n }
        [many] Новых { $n }
       *[other] Новых { $n }
    }
ui-import-overwrite-n =
    { $n ->
        [one] К перезаписи { $n }
        [few] К перезаписи { $n }
        [many] К перезаписи { $n }
       *[other] К перезаписи { $n }
    }
ui-import-ready-n =
    { $n ->
        [one] К импорту { $n }
        [few] К импорту { $n }
        [many] К импорту { $n }
       *[other] К импорту { $n }
    }
ui-import-existing-n =
    { $n ->
        [one] Уже есть { $n }
        [few] Уже есть { $n }
        [many] Уже есть { $n }
       *[other] Уже есть { $n }
    }
ui-import-total-n =
    { $n ->
        [one] Конфигураций { $n }
        [few] Конфигураций { $n }
        [many] Конфигураций { $n }
       *[other] Конфигураций { $n }
    }
ui-import-unsupported-n =
    { $n ->
        [one] Недоступно { $n }
        [few] Недоступно { $n }
        [many] Недоступно { $n }
       *[other] Недоступно { $n }
    }
ui-import-selected =
    { $n ->
        [one] Выбрано { $n } · Доступно { $total }
        [few] Выбрано { $n } · Доступно { $total }
        [many] Выбрано { $n } · Доступно { $total }
       *[other] Выбрано { $n } · Доступно { $total }
    }
ui-import-encrypted = Данные для входа хранятся в зашифрованном виде
ui-import-section =
    { $n ->
        [one] { $group } { $n }
        [few] { $group } { $n }
        [many] { $group } { $n }
       *[other] { $group } { $n }
    }
ui-import-address = Адрес
ui-import-duplicates = Существующие хосты
ui-import-duplicates-skip = Пропустить
ui-import-duplicates-mixed = Частичная замена
ui-import-target = Куда импортировать
ui-import-target-keep = Сохранить группы
ui-import-target-new = Новая группа…
ui-import-target-name = Имя группы
ui-import-ignored = Пропущено
ui-import-show-details = Показать детали
ui-import-hide-details = Скрыть детали
ui-select-all = Выбрать всё
ui-import-has-password = Пароль прочитан
ui-import-keys = Закрытые ключи
ui-import-keys-n =
    { $n ->
        [one] Закрытых ключей { $n }
        [few] Закрытых ключей { $n }
        [many] Закрытых ключей { $n }
       *[other] Закрытых ключей { $n }
    }
ui-import-passphrase = Парольная фраза
ui-import-unsupported = Не поддерживается
ui-import-report = Импорт завершён
ui-import-password-failed = Пароли для повторного ввода
ui-done = Готово
ui-settings-keys = Хосты и ключи SSH
ui-key-generate = Создать ключ
ui-key-import = Импортировать закрытый ключ
ui-key-name = Имя
ui-key-file = Выбрать файл…
ui-key-file-too-large = Файл больше 1 МиБ
ui-key-passphrase = Парольная фраза
ui-key-algorithm = Тип
ui-key-fingerprint = Отпечаток
ui-key-used-by = Используется на
ui-key-unused = Свободен
ui-keys-title = Хосты и ключи SSH
ui-known-hosts = Доверенные хосты
ui-keys-root = Главный ключ
ui-keys-root-stored = Хранится в системной связке ключей
    .windows = Хранится в диспетчере учётных данных Windows
    .linux = Хранится в системной связке ключей
ui-keys-root-protected = Защищён паролем блокировки
ui-keys-root-unprotected = Без пароля блокировки
ui-keys-records = Записи
ui-key-state = Статус
ui-key-created = Создан
ui-key-state-weak = Не соответствует политике ключей
ui-key-state-pending = Не развёрнут
ui-key-no-export = Экспорт недоступен
ui-known-host = Хост
ui-known-host-used-by = Связанные хосты
ui-known-host-added = Дата первого доверия
ui-known-host-remove = Отозвать доверие
ui-known-host-remove-confirm = Отозвать доверие к «{ $host }»?
ui-known-host-remove-note = При следующем подключении снова проверьте отпечаток хоста. Сохранённые хосты не изменятся. Записи доверия OpenSSH могут продолжать действовать.
ui-known-hosts-empty = Нет доверенных хостов
ui-key-public = Открытый ключ
ui-key-copy = Копировать открытый ключ
ui-key-deploy-target = Развернуть на
ui-key-deploy = Развернуть
ui-key-deployments = Развёртывания
ui-key-rename = Переименовать
ui-key-delete = Удалить ключ
ui-key-delete-confirm = Удалить этот ключ?
ui-create = Создать
ui-prompt-hostkey-title = Проверить отпечаток хоста
ui-prompt-password-title = Пароль
ui-prompt-auth-title = Аутентификация
ui-prompt-trust = Доверять и подключиться
ui-prompt-submit = Продолжить
ui-prompt-more-n =
    { $n ->
        [one] Ещё ожидают { $n }
        [few] Ещё ожидают { $n }
        [many] Ещё ожидают { $n }
       *[other] Ещё ожидают { $n }
    }
ui-hostkey-details = Показать детали
ui-hostkey-known = Прежний отпечаток
ui-hostkey-presented = Новый отпечаток
ui-hostkey-replace = Заменить и доверять
ui-hostkey-trust = Доверять этому ключу хоста
ui-hostkey-fingerprint = Отпечаток
ui-banner-dismiss = Закрыть
ui-forwards-scope-all = Все
ui-forwards-scope-running = Работает
ui-forwards-scope-stopped = Остановлен
ui-forwards-scope-failed = Ошибка запуска
ui-forwards-running-count =
    { $n ->
        [one] Активно { $n }
        [few] Активно { $n }
        [many] Активно { $n }
       *[other] Активно { $n }
    }
ui-forward-new = Новый проброс портов
ui-forwards-stop-all = Остановить все
ui-forwards-stop-all-confirm = Остановить все пробросы портов?
ui-forwards-stop-all-note = Остановка { $names } разорвёт подключения через эти порты.
ui-forwards-empty = Нет правил проброса
ui-forwards-no-match = Нет подходящих правил
ui-clear-filter = Сбросить фильтр
ui-forward-kind-local = Локальный проброс
ui-forward-kind-remote = Удалённый проброс
ui-forward-kind-dynamic = Динамический прокси
ui-forward-about-local = Связывает сервис удалённой сети с локальным портом, например для доступа с этого Mac к базе данных хоста.
    .windows = Связывает сервис удалённой сети с локальным портом, например для доступа с этого компьютера к базе данных хоста.
    .linux = Связывает сервис удалённой сети с локальным портом, например для доступа с этого компьютера к базе данных хоста.
ui-forward-about-remote = Открывает локальный порт удалённому хосту, например для доступа с хоста к тестовому сервису на этом Mac.
    .windows = Открывает локальный порт удалённому хосту, например для доступа с хоста к тестовому сервису на этом компьютере.
    .linux = Открывает локальный порт удалённому хосту, например для доступа с хоста к тестовому сервису на этом компьютере.
ui-forward-about-dynamic = Открывает локальный прокси SOCKS5. Весь его трафик идёт через этот хост.
ui-forward-title-edit = Изменить проброс портов
ui-forward-kind = Тип
ui-forward-host = Хост
ui-forward-host-placeholder = Хост не выбран
ui-forward-bind = Адрес прослушивания
ui-forward-bind-remote-note = Доступ к порту определяет сервер. Пустое поле запрашивает все адреса.
ui-forward-port = Порт прослушивания
ui-forward-target-host = Целевой хост
ui-forward-target-port = Целевой порт
ui-forward-auto-start = Запускать при подключении SSH
ui-forward-node-local = Локально
ui-forward-node-exit = Выход
ui-forward-node-remote = Удалённый хост
ui-forward-action-start = Запустить
ui-forward-action-stop = Остановить
ui-forward-action-open = Открыть в браузере
ui-forward-open-failed = Не удалось открыть адрес
ui-forward-delete-confirm = Удалить это правило проброса?
ui-forwards-detail = Сведения
ui-forwards-sidebar-kinds = Типы
ui-forwards-sidebar-hosts = Хосты
ui-forward-detail-listen-local = Локальный адрес прослушивания
ui-forward-detail-listen-remote = Запрошенный адрес на хосте
ui-forward-detail-target = Адрес назначения
ui-forward-detail-since = Время работы
ui-forward-detail-traffic = Всего трафика
ui-forward-traffic-history = Трафик за 5 мин
ui-forward-detail-open =
    { $n ->
        [one] Активных подключений { $n }
        [few] Активных подключений { $n }
        [many] Активных подключений { $n }
       *[other] Активных подключений { $n }
    }
ui-forward-detail-events = События
ui-forward-detail-access = Доступ с устройств
ui-forward-access-local = Только этот Mac
    .windows = Только этот компьютер
    .linux = Только этот компьютер
ui-forward-access-server = Определяет сервер
ui-forward-reconnect-note = Приостановить проброс до переподключения
ui-yes = Да
ui-no = Нет

ui-root-change-title = Сменить главный ключ
ui-root-change-note = Сохраните эти 24 слова до подтверждения. До этого можно отменить смену, закрыв окно. После подтверждения дождитесь завершения. Сохраните старые слова для доступа к прежним копиям.
ui-root-change-progress = Смена главного ключа…
ui-root-change-mark-failed = Новый главный ключ действует, но Rokan не смог отметить ключ восстановления как сохранённый. Повторная попытка сохранит только статус.
ui-root-change-retry = Повторить сохранение статуса
ui-root-change-confirm = Слова сохранены, сменить ключ
ui-root-change-complete = Главный ключ изменён. Экспортируйте новую копию для нового ключа восстановления.
ui-root-change-export = Экспортировать новую копию…
ui-root-change-restart-title = Перезапустите Rokan

activity-connected = Установлено подключение к { $name }
activity-disconnected = Связь с { $name } прервана
activity-failed = Не удалось подключиться к { $name }
activity-bell = { $name } · Звонок терминала
activity-cpu-raised = Загрузка CPU на { $name } превысила порог
activity-cpu-cleared = Загрузка CPU на { $name } в норме
activity-memory-raised = Использование памяти на { $name } превысило порог
activity-memory-cleared = Использование памяти на { $name } в норме
activity-disk-raised = Заполнение диска на { $name } превысило порог
activity-disk-cleared = Заполнение диска на { $name } в норме
activity-upload-done = Файл { $file } отправлен на { $name }
activity-upload-failed = Ошибка отправки на { $name }
activity-download-done = Скачивание с { $name } завершено
activity-download-failed = Ошибка скачивания с { $name }
activity-detail-exit =
    { $code ->
        [one] Код выхода { $code }
        [few] Код выхода { $code }
        [many] Код выхода { $code }
       *[other] Код выхода { $code }
    }
activity-detail-usage =
    { $percent ->
        [one] Использовано { $percent }
        [few] Использовано { $percent }
        [many] Использовано { $percent }
       *[other] Использовано { $percent }
    }
activity-detail-done = { $size }

tray-ssh-count =
    { $n ->
        [one] { $n } подключение
        [few] { $n } подключения
        [many] { $n } подключений
       *[other] { $n } подключения
    }
tray-local-count =
    { $n ->
        [one] { $n } локальный терминал
        [few] { $n } локальных терминала
        [many] { $n } локальных терминалов
       *[other] { $n } локального терминала
    }
tray-forwards-count =
    { $n ->
        [one] { $n } проброс портов
        [few] { $n } проброса портов
        [many] { $n } пробросов портов
       *[other] { $n } проброса портов
    }
tray-transfers-count =
    { $n ->
        [one] { $n } передача
        [few] { $n } передачи
        [many] { $n } передач
       *[other] { $n } передачи
    }
tray-pinned-count =
    { $n ->
        [one] { $n } закреплённый хост
        [few] { $n } закреплённых хоста
        [many] { $n } закреплённых хостов
       *[other] { $n } закреплённого хоста
    }
tray-counts-list = { $left }, { $right }
tray-quit-message = Сейчас активно следующее — { $summary }. При выходе из Rokan эта работа завершится.
tray-quit-message-transfers = { tray-quit-message } Незавершённые передачи будут отменены.
tray-quit-unsaved = Несохранённые файлы: { $names }. При выходе изменения будут потеряны.

ui-tray-label = Rokan
ui-tray-label-attention = Rokan требует внимания
ui-tray-label-locked = Rokan заблокирован
ui-tray-sessions =
    { $n ->
        [one] Подключено { $n }
        [few] Подключено { $n }
        [many] Подключено { $n }
       *[other] Подключено { $n }
    }
ui-tray-notification = Новое уведомление
ui-tray-reconnecting = Переподключение
ui-tray-disconnected = Отключено
ui-tray-more =
    { $n ->
        [one] Ещё { $n }…
        [few] Ещё { $n }…
        [many] Ещё { $n }…
       *[other] Ещё { $n }…
    }
ui-tray-idle = Нет событий
ui-tray-open = Показать главное окно

pin-limit = Можно закрепить до четырёх хостов.
pin-metrics = Выберите от одного до трёх разных показателей.
pin-key-unknown = Для проверки неизвестного ключа хоста откройте терминал.
pin-key-changed = Ключ хоста изменён или отозван. Проверьте его перед переподключением.
pin-key-undecidable = Не удалось проверить ключ хоста.
pin-interaction = Для подключения к хосту нужен интерактивный вход.
pin-failed = Не удалось подключиться к хосту.
background-retrying = Не удалось подключиться. Повторные попытки в фоне.

ui-pin-ordinal =
    { $n ->
        [one] Закреплённый хост { $n }
        [few] Закреплённый хост { $n }
        [many] Закреплённый хост { $n }
       *[other] Закреплённый хост { $n }
    }
ui-pin-connecting = Подключение
ui-pin-needs-trust = Требуется доверие
ui-pin-disk = Диск
ui-pin-cpu-trend = CPU · 3 мин
ui-pin-unpin = Открепить
ui-settings-menubar = Строка меню
ui-settings-tray = Системный трей
ui-pin-servers = Закреплённые хосты
ui-pin-add = Добавить хост
ui-pin-add-placeholder = Выбрать хост…
ui-pin-limit-hint = Можно закрепить до четырёх хостов.
ui-pin-style = Вид значка
ui-pin-bars = Столбцы
ui-pin-rings = Кольца
ui-pin-number = Число
ui-pin-show-names = Краткие имена
ui-pin-hide-when-locked = Скрывать при блокировке
ui-pin-hide-default = Скрывать значок Rokan при закреплённых хостах
ui-shot-buttons = Кнопки
ui-shot-primary = Основная
ui-shot-secondary = Дополнительная
ui-shot-text = Текстовая
ui-shot-danger = Опасное действие
ui-shot-delete = Удалить хост
ui-shot-default = По умолчанию
ui-shot-hover = Наведение
ui-shot-pressed = Нажато
ui-shot-focus = Фокус клавиатуры
ui-shot-disabled = Отключено
ui-shot-controls = Кнопки со значками, переключатели и флажки
ui-shot-badge = Есть уведомление
ui-shot-open = Развёрнуто
ui-shot-closed = Свёрнуто
ui-shot-absent = Недоступно на этой странице
ui-shot-unchecked = Не выбрано
ui-shot-checked = Выбрано
ui-shot-mixed = Выбрано частично
ui-shot-tabs = Вкладки и сегменты
ui-shot-disk-usage = Использование диска
ui-shot-container-list = Список контейнеров
ui-shot-nginx-status = Статус nginx
ui-shot-nginx-log = Журнал ошибок nginx
ui-shot-update-packages = Обновить списки пакетов
ui-shot-panels = Панели
ui-shot-bell = prod-web-01 · claude · Звонок терминала
ui-shot-usage = prod-db-01 · /var занято 91%
ui-shot-connected = Установлено подключение к prod-web-01
ui-shot-key = Ключ SSH id_ed25519
ui-shot-forward = Запущен проброс 8080 → prod-web-01:8080
ui-shot-disconnected = Связь с test-worker-01 прервана
ui-shot-server-closed = Сервер закрыл соединение
ui-shot-table = Таблица
ui-shot-production = Рабочая среда
ui-shot-system = Система
ui-shot-latency = Задержка
ui-shot-recent = Последнее подключение 4 часа назад
ui-host-never = Ещё не подключались
ui-shot-inputs = Ввод и отметки
ui-shot-error = Ошибка ввода
ui-shot-invalid = Введите корректное имя хоста или IP-адрес
ui-shot-near = Близко к порогу
ui-shot-denied = Отклонено
ui-shot-claude-ask = Увеличить тайм-аут проверки с 3 до 5 с и добавить тест
ui-shot-claude-edited = Изменено
ui-shot-claude-run = Выполнено
ui-shot-claude-commit = Зафиксировать изменения?
ui-shot-claude-choices = 1. Да   2. Да, больше не спрашивать   3. Нет
ui-menu-check-updates = Проверить обновления…
ui-menu-install-update = Установить { $version } и перезапустить…
ui-settings-about = О программе
ui-about-version = Версия { $version }
ui-settings-updates = Обновления
ui-update-check = Проверить обновления
ui-update-to = Обновить до { $version }
ui-update-install = Установить и перезапустить
ui-update-checking = Проверка…
ui-update-up-to-date = Установлена последняя версия
ui-update-downloading = Скачивание { $version }…
ui-update-ready = Версия { $version } загружена
ui-update-button = Обновить
ui-update-failed = Не удалось обновить до { $version }. Нажмите, чтобы повторить
ui-update-hide = Скрыть на 3 дня
ui-update-hidden = Обновление скрыто на 3 дня. Оно доступно в настройках, в разделе «О программе»
ui-update-move = Для автообновления переместите Rokan в папку «Программы»
ui-update-install-required = Для автоматических обновлений установите Rokan с помощью установщика
ui-update-off = Обновления в этой сборке недоступны
ui-update-system = Доступна версия { $version }. Установите её через обновление программ системы
ui-update-auto-download = Загружать обновления автоматически
ui-update-auto-download-hint = Загрузка идёт в фоне. Уведомление появится здесь и в меню приложения. Установка начнётся при выходе из Rokan или по нажатию «Установить и перезапустить».
    .windows = Обновления загружаются в фоне и устанавливаются при выходе из Rokan. Здесь можно установить обновление сразу и перезапустить Rokan.
    .linux = Обновления загружаются в фоне и устанавливаются при выходе из Rokan. Здесь можно установить обновление сразу и перезапустить Rokan.
ui-release-notes = История изменений
ui-release-notes-current = Изменения в этой версии
ui-release-notes-new = Изменения в { $version }
ui-release-notes-missing = Нет в этой сборке
ui-update-relaunch-title = Установить обновление и перезапустить?
ui-update-relaunch-busy =
    { $transfers ->
        [one] Активных передач — { $transfers }. Локальных терминалов — { $local }. При перезапуске передачи прервутся, а локальные терминалы закроются.
        [few] Активных передач — { $transfers }. Локальных терминалов — { $local }. При перезапуске передачи прервутся, а локальные терминалы закроются.
        [many] Активных передач — { $transfers }. Локальных терминалов — { $local }. При перезапуске передачи прервутся, а локальные терминалы закроются.
       *[other] Активных передач — { $transfers }. Локальных терминалов — { $local }. При перезапуске передачи прервутся, а локальные терминалы закроются.
    }
ui-update-relaunch = Перезапустить
ui-chart-seconds-ago =
    { $n ->
        [one] { $n } секунду назад
        [few] { $n } секунды назад
        [many] { $n } секунд назад
       *[other] { $n } секунды назад
    }
ui-command-history-button = История команд
ui-monitor-other-interfaces = Другие сетевые интерфейсы
ui-monitor-processes-by = По столбцу «{ $column }»
ui-activity-alerts-count =
    { $n ->
        [one] Оповещений { $n }
        [few] Оповещений { $n }
        [many] Оповещений { $n }
       *[other] Оповещений { $n }
    }
ui-monitor-range = Интервал
ui-host-delete-note = Сохранённые настройки хоста будут удалены без возможности отмены.
ui-host-resources = Ресурсы
ui-host-by-cpu = По загрузке CPU
ui-host-disk-help = Максимум по точкам монтирования
ui-host-transfer-count =
    { $n ->
        [one] В работе { $n }
        [few] В работе { $n }
        [many] В работе { $n }
       *[other] В работе { $n }
    }
ui-columns-visible = Видимые столбцы
ui-columns-fixed = Всегда видно
ui-import-warnings = Предупреждения импорта
ui-host-connecting = Установка соединения
ui-host-reconnecting =
    { $attempt ->
        [one] Переподключение · Попытка { $attempt } · Повтор через { $secs } с
        [few] Переподключение · Попытка { $attempt } · Повтор через { $secs } с
        [many] Переподключение · Попытка { $attempt } · Повтор через { $secs } с
       *[other] Переподключение · Попытка { $attempt } · Повтор через { $secs } с
    }
ui-host-stop = Остановить попытки
ui-host-login-failed = Ошибка входа
ui-host-login-edit = Изменить хост…
ui-host-failed = Ошибка подключения
ui-host-key-changed = Ключ хоста изменён
ui-host-key-review = Проверить ключ
ui-host-columns = Видимые столбцы · Перетащите для сортировки
ui-host-size-columns = Подобрать ширину
ui-monitor-cores = По ядрам
monitor-read-timeout = Истекло время ожидания показаний.
monitor-no-reading = Хост не вернул корректных показаний.
ui-monitor-updating = Обновление
ui-monitor-stale = Данные устарели
ui-monitor-unavailable = Данные недоступны
ui-monitor-error = Исходная ошибка
ui-monitor-source = Источник данных
ui-monitor-load-minute = За 1 мин
ui-login-address = Адрес
ui-login-attempted = Испробованные способы входа
ui-login-available = Доступные способы входа
ui-login-server = Ответ сервера
ui-login-raw = Исходная ошибка
ui-login-copy = Копировать сведения
ui-empty-hosts-note = Создайте хост или импортируйте хосты из конфигурации SSH. На новом Mac восстановите данные из файла или облака.
    .windows = Импортируйте хосты из файла конфигурации SSH.
    .linux = Создайте хост или импортируйте хосты из конфигурации SSH. На новом компьютере восстановите данные из файла или облака.
ui-empty-hosts-import = Импорт из конфигурации SSH…
ui-search-select = Выбрать
ui-search-open = Открыть
ui-replace-title = Заменить «{ $name }»?
ui-monitor-limits = Пороги оповещений
ui-search-current = Текущий хост
ui-search-ranked = Хосты · Сначала с меньшей задержкой
ui-search-actions = Действия
ui-search-terminal = Открыть терминал
ui-search-address = Использовать адрес { $address }
ui-search-create = Создать хост для { $address }
ui-search-connect = Подключиться к { $name }
ui-search-host-terminal = Открыть терминал на { $name }
ui-search-fill = Вставить в командную строку
ui-search-nothing = Нет совпадений для «{ $query }»
ui-filter-note = Измените запрос или сбросьте фильтры.
batch-invalid = Настройки хоста могли измениться. Проверьте команду и выбранные хосты, затем подтвердите ещё раз.
batch-busy = Все 20 заданий активны. Остановите команду или дождитесь завершения.
batch-no-code = Сервер закрыл канал без кода завершения.
ui-batch = Пакетный запуск
ui-batch-exit = Выйти из пакетного режима
ui-batch-selected =
    { $count ->
        [one] Выбрано хостов { $count }
        [few] Выбрано хостов { $count }
        [many] Выбрано хостов { $count }
       *[other] Выбрано хостов { $count }
    }
ui-batch-targets =
    { $count ->
        [one] Целевые хосты · { $count }
        [few] Целевые хосты · { $count }
        [many] Целевые хосты · { $count }
       *[other] Целевые хосты · { $count }
    }
ui-batch-first = Сначала подключение
ui-batch-hint = Хосты подключатся до запуска.
ui-batch-limit = Запуск от имени пользователя входа каждого хоста. Тайм-аут — 60 секунд.
ui-batch-clear = Снять выделение
ui-batch-command = Введите команду
ui-batch-run =
    { $count ->
        [one] Запустить на выбранных хостах ({ $count })
        [few] Запустить на выбранных хостах ({ $count })
        [many] Запустить на выбранных хостах ({ $count })
       *[other] Запустить на выбранных хостах ({ $count })
    }
ui-batch-confirm =
    { $count ->
        [one] Запустить на выбранных хостах ({ $count })?
        [few] Запустить на выбранных хостах ({ $count })?
        [many] Запустить на выбранных хостах ({ $count })?
       *[other] Запустить на выбранных хостах ({ $count })?
    }
ui-batch-note = Команда выполняется от имени пользователя входа каждого хоста. Отменить действие нельзя. Результаты появятся ниже.
ui-batch-execute = Выполнить
ui-batch-results = Результаты
ui-batch-summary =
    { $count ->
        [one] Всего { $count } · ОК { $ok } · Ош. { $failed } · Идёт { $active }
        [few] Всего { $count } · ОК { $ok } · Ош. { $failed } · Идёт { $active }
        [many] Всего { $count } · ОК { $ok } · Ош. { $failed } · Идёт { $active }
       *[other] Всего { $count } · ОК { $ok } · Ош. { $failed } · Идёт { $active }
    }
ui-batch-retry = Повторить неудачные
ui-batch-copy = Копировать всё
ui-batch-running = Выполняется
ui-batch-timeout = Тайм-аут (на хосте может ещё выполняться)
ui-batch-stopped = Остановлено (на хосте может ещё выполняться)
ui-batch-code =
    { $code ->
        [one] Код выхода { $code }
        [few] Код выхода { $code }
        [many] Код выхода { $code }
       *[other] Код выхода { $code }
    }
ui-batch-time =
    { $seconds ->
        [one] { $seconds } с
        [few] { $seconds } с
        [many] { $seconds } с
       *[other] { $seconds } с
    }
ui-batch-truncated = Вывод обрезан до 1 МБ
ui-batch-show =
    { $count ->
        [one] Показать всё (строк — { $count })
        [few] Показать всё (строк — { $count })
        [many] Показать всё (строк — { $count })
       *[other] Показать всё (строк — { $count })
    }
ui-batch-collapse = Показать первые пять строк
ui-batch-history = Последние запуски
ui-batch-select = Выбрать «{ $name }»
quick-invalid = Введите корректное имя и команду.
quick-group-mismatch = Порядок команд можно менять только внутри группы.
quick-missing = Команды больше нет.
ui-quick = Быстрые команды
ui-quick-manage = Управление быстрыми командами…
ui-quick-add = Новая быстрая команда
ui-quick-command = Команда
ui-quick-order = Перетащите команды на панели команд для изменения порядка.
ui-quick-edit = Изменить «{ $name }»
ui-quick-help = Вставка вводит команду в текущую панель. Немедленный запуск также нажимает Return. При синхронизации ввода команда отправляется во все принимающие панели.
    .windows = Вставка вводит команду в текущую панель. Немедленный запуск также нажимает Enter. При синхронизации ввода команда отправляется во все принимающие панели.
    .linux = Вставка вводит команду в текущую панель. Немедленный запуск также нажимает Enter. При синхронизации ввода команда отправляется во все принимающие панели.
ui-quick-modified = Изменено { $date }
ui-quick-delete = Удалить «{ $name }»?
ui-quick-delete-note = Сохранённая команда будет удалена без возможности отмены.
ui-quick-name-required = Введите имя.
ui-quick-command-required = Введите команду.
widgets-invalid = В раскладке мониторинга есть неизвестный или повторяющийся элемент.
ui-widgets-edit = Настроить панели мониторинга
ui-widgets-add = Добавить показатели
ui-widgets-reset = Вернуть исходное расположение
ui-widgets-bar = Полоса
ui-widgets-ring = Кольцо
ui-widgets-line = Линия
ui-widgets-value = Значение
ui-widgets-remove = Убрать «{ $name }»
ui-widgets-latency = Задержка
ui-widgets-rate = Относительно пика за 3 минуты
tray-batches-count =
    { $n ->
        [one] { $n } активное пакетное задание
        [few] { $n } активных пакетных задания
        [many] { $n } активных пакетных заданий
       *[other] { $n } активных пакетных заданий
    }
ui-update-batches =
    { $n ->
        [one] Активных пакетных заданий — { $n }. Удалённые команды могут продолжить работу.
        [few] Активных пакетных заданий — { $n }. Удалённые команды могут продолжить работу.
        [many] Активных пакетных заданий — { $n }. Удалённые команды могут продолжить работу.
       *[other] Активных пакетных заданий — { $n }. Удалённые команды могут продолжить работу.
    }
quick-read-error = Загружены не все быстрые команды. Исходные данные сохранены, редактирование отключено.
ui-login-no-banner = Нет данных
ui-files-root = Корневой каталог
ui-files-ancestors = Показывать скрытые родительские каталоги
ui-settings-interface = Интерфейс
ui-security-credentials = Пароль и ключ восстановления
ui-batch-output-note = Стандартный вывод и ошибки в порядке поступления, до 1 МБ на хост
ui-keys-tab = Ключи

containers-connecting = Подключение…
containers-loading = Загрузка контейнеров…
containers-unavailable = Хост недоступен. Попробуйте подключиться заново.
containers-not-installed = Команда docker не найдена. Установите Docker, чтобы видеть здесь контейнеры, образы, тома и сети.
containers-denied = Нет доступа к Docker. sudo без пароля недоступна. После вступления в группу docker подключитесь заново. Её участники получают права root.
containers-daemon-down = Служба docker.service неактивна.
containers-no-compose = Для управления проектами установите Docker Compose.
containers-changed = Контейнер изменился. Проверьте обновлённый список.
containers-invalid-env = Задайте переменные в формате NAME=value. Имя не может содержать пробельные символы или начинаться с #.
containers-invalid-image = Введите корректное имя образа.
containers-invalid-output = Некорректный ответ Docker.
containers-newline = Переносы строк запрещены. Вводите каждое сопоставление и переменную отдельно.
containers-nul = В полях запрещены нулевые символы.
containers-file-error = Не удалось прочитать файл Compose. Проверьте права, кодировку UTF-8 и ограничение размера в 1 МиБ.
containers-in-use = Том используется контейнерами { $names }. Перед удалением тома остановите и удалите { $names }.
containers-builtin = Встроенные сети удалить нельзя.
containers-no-dangling = Нет неиспользуемых образов без тегов.
containers-cancelled = Загрузка отменена.
containers-ended = Завершено.
containers-exit =
    { $code ->
        [one] Docker завершился с кодом { $code }.
        [few] Docker завершился с кодом { $code }.
        [many] Docker завершился с кодом { $code }.
       *[other] Docker завершился с кодом { $code }.
    }
containers-closed = Удалённый канал закрыт без кода выхода.
containers-route-changed = Подключение изменено или закрыто.
containers-too-slow = Поток закрыт из-за слишком быстрого вывода.
containers-disconnected = Соединение SSH потеряно.
containers-start = Пуск
containers-stop = Остановить
containers-restart = Перезапустить
containers-remove = Удалить контейнер
containers-start-all = Запустить все
containers-stop-all = Остановить все
containers-restart-all = Перезапустить все
containers-rebuild = Пересобрать и запустить
containers-down = Остановить и удалить (down)
containers-remove-image = Удалить образ
containers-prune = Очистить
containers-remove-volume = Удалить том
containers-remove-network = Удалить сеть
containers-run = Создать контейнер
containers-pull = Загрузить образ
containers-stop-title = Остановить «{ $name }»?
containers-stop-body = Сервисы в контейнере остановятся.
containers-remove-title = Удалить контейнер «{ $name }»?
containers-remove-body = Контейнер, изменения его файловой системы и журналы будут удалены. Образ { $extra } останется.
containers-image-title = Удалить образ «{ $name }»?
containers-image-body = Контейнеры не используют образ. Удаление освободит до { $size }. Для повторного использования снова загрузите образ.
containers-prune-title = Очистить образы без тегов?
containers-prune-body = Эти образы без тегов не используются. Удаление освободит до { $size }.
containers-stop-all-title = Остановить все контейнеры в «{ $name }»?
containers-stop-all-body = Эти контейнеры остановятся, работа их сервисов прервётся. { $extra }
containers-down-title = Остановить и удалить проект Compose «{ $name }»?
containers-mounts-unknown = Не удалось прочитать точки монтирования. Анонимные тома останутся.
containers-tag-body = Удаляется выбранный тег. Другие теги останутся. Удаление последнего тега может удалить и образ.
containers-down-body = docker compose down остановит и удалит { $extra } и сети проекта. Записываемые слои контейнеров и журналы будут удалены. Именованные тома останутся.
containers-volume-title = Удалить том «{ $name }»?
containers-volume-body = Все данные тома будут удалены безвозвратно.
containers-network-title = Удалить сеть «{ $name }»?
containers-network-body = Для повторного использования сеть придётся создать заново.

ui-container-add-env = Добавить переменную окружения
ui-container-add-mount = Добавить монтирование
ui-container-add-port = Добавить сопоставление портов
ui-container-anonymous = Удалить и анонимные тома
ui-container-attached = Подключённые контейнеры
ui-container-background = Продолжить в фоне
ui-container-anonymous-mark = Анонимный
ui-container-builtin = Встроенная
ui-container-check = Проверить снова
ui-container-choose = Выберите хост
ui-container-compose = Файл Compose
ui-container-create = Создать и запустить
ui-container-created = Создан
ui-container-dangling = Без тега
ui-container-unless = До ручного стопа
ui-container-unless-short = Если не остановлен (unless-stopped)
ui-container-always = Всегда перезапускать
ui-container-never = Не перезапускать
ui-container-failure = При ошибке
ui-container-passed = Норма
ui-container-starting = Проверка
ui-container-unhealthy = Не пройдена
ui-container-interval =
    { $n ->
        [one] Раз в { $n } с
        [few] Раз в { $n } с
        [many] Раз в { $n } с
       *[other] Раз в { $n } с
    }
ui-container-ip = IP-адрес
ui-container-limit = Лимит памяти
ui-container-folder = Каталог
ui-container-volume = Том
ui-container-exited = Выход · { $time }
ui-container-exit-code =
    { $code ->
        [one] Завершён { $time } назад (код { $code })
        [few] Завершён { $time } назад (код { $code })
        [many] Завершён { $time } назад (код { $code })
       *[other] Завершён { $time } назад (код { $code })
    }
ui-container-paused = Приостановлено
ui-container-starting-again = Перезапуск
ui-container-created-state = Создан
ui-container-denied-user = У { $user } нет доступа к Docker
ui-container-denied-hint = sudo без пароля также недоступна. Добавьте { $user } в группу docker и подключитесь заново. Участники группы получают права root.
ui-container-no-config = Нет доступного файла конфигурации Compose для этого проекта.
ui-container-denied = Доступ запрещён
ui-container-details = Сведения
ui-container-down = Служба Docker не запущена
ui-container-driver = Драйвер
ui-container-empty = На хосте пока нет контейнеров
ui-container-empty-hint = Создайте контейнер из имеющегося образа или сначала загрузите образ.
ui-container-enter = Открыть терминал контейнера
ui-container-enter-after = Открыть терминал после создания
ui-container-env = Переменные окружения
ui-container-failed = Ошибка подключения
ui-container-follow = Следить за журналом
ui-container-forward = Проброс
ui-container-frequency = Обновлять каждые 2 с
ui-container-health = Проверка состояния
ui-container-healthy = Исправен
ui-container-hide = Скрыть
ui-container-name = Имя
ui-container-memory = Память
ui-container-image = Образ
ui-container-images = Образы
ui-container-install = Инструкция по установке
ui-container-levels = Все уровни журнала
ui-container-location = Расположение
ui-container-logs = Журналы
ui-container-missing = На { $host } не установлен Docker
ui-container-mount-map = Монтирование · Том или путь на хосте → путь в контейнере
ui-container-mounted = Смонтирован в
ui-container-mounts = Монтирования
ui-container-networks = Сети
ui-container-new-version = Загрузить новую версию
ui-container-no-health = Нет проверки
ui-container-port-map = Порты · Порт хоста → порт контейнера
ui-container-ports = Порты
ui-container-preview = Команда для запуска на { $host }
ui-container-projects = Проекты Compose
ui-container-prune = Очистить образы без тегов…
ui-container-pulling = Загрузка…
ui-container-readonly = Только чтение
ui-container-repo = Репозиторий:тег
ui-container-repull = Загрузить снова
ui-container-resources = Ресурсы
ui-container-restart = Политика перезапуска
ui-container-restarts = Перезапуски
ui-container-reveal = Показать
ui-container-run-image = Создать контейнер из образа
ui-container-scope = Область
ui-container-search-logs = Поиск в журнале
ui-container-size = Размер
ui-container-standalone = Отдельные контейнеры
ui-container-status = Статус
ui-container-stop-pull = Остановить загрузку
ui-container-unmounted = Не смонтирован
ui-container-unused = Не используется
ui-container-update = Скачать образ
ui-container-uptime = Аптайм
ui-container-use = Использование
ui-container-used = Используется
ui-container-users = Контейнеры с этим образом
ui-container-view-compose = Открыть файл Compose
ui-container-volumes = Тома

containers-invalid-resource = Введите имя. Каждое поле должно занимать одну строку до 4096 байт.
containers-create-volume = Создать том
containers-create-network = Создать сеть
containers-prune-system = Очистить неиспользуемые ресурсы
containers-system-title = Очистить неиспользуемые ресурсы Docker?
containers-system-body = Эти ресурсы, включая изменения и журналы остановленных контейнеров, будут удалены безвозвратно. Тома и образы с тегами останутся. Освободится примерно { $size }, с учётом общих слоёв может быть меньше.
containers-system-stopped = Все остановленные контейнеры
containers-system-networks = Сети без контейнеров
containers-system-images = Образы без тегов
containers-system-cache = Неиспользуемый кеш сборки
ui-container-image-created = Дата создания образа
ui-container-command = Команда запуска
ui-container-architecture = Архитектура
ui-container-layers = Слои
ui-container-default-command = Команда по умолчанию
ui-container-workdir = Рабочий каталог
ui-container-subnet = Подсеть
ui-container-optional-subnet = Подсеть (необязательно)
ui-container-gateway = Шлюз

ai-tier-read-only = Только чтение
ai-tier-full = Команды
ai-port-in-use =
    { $port ->
        [one] Порт { $port } занят. Выберите другой порт MCP.
        [few] Порт { $port } занят. Выберите другой порт MCP.
        [many] Порт { $port } занят. Выберите другой порт MCP.
       *[other] Порт { $port } занят. Выберите другой порт MCP.
    }
ai-mcp-failed = Не удалось запустить сервер MCP.
ai-socket-failed = Не удалось запустить службу командной строки.
ai-invalid-id = Неверный ID выбранного элемента.

ui-ai-settings = Доступ ИИ и ключи доступа
ui-ai-keys = Ключи доступа
ui-ai-calls = История вызовов
ui-ai-clients = Настройка клиента
ui-ai-services = Локальные службы
ui-ai-mcp = Сервер MCP
ui-ai-cli = Служба командной строки
ui-ai-port = Порт MCP
ui-ai-port-hint = Введите порт от 1 до 65535.
ui-ai-open = Открыть AI
ui-ai-local = Только локально · Для работы с инструментами снимите блокировку
ui-ai-listening = Слушает
ui-ai-stopped = Не слушает
ui-ai-new = Новый ключ доступа
ui-ai-edit = Изменить ключ доступа
ui-ai-all = Все
ui-ai-active = Включено
ui-ai-inactive = Неактивен
ui-ai-tier = Права
ui-ai-scope = Область доступа
ui-ai-future = Выберите дату и время в будущем.
ui-ai-expires = Срок действия
ui-ai-last = Активность
ui-ai-count = Вызовы
ui-ai-never = Бессрочно
ui-ai-expired = Срок истёк
ui-ai-revoked = Отозвано
ui-ai-revoke = Отозвать
ui-ai-revoke-title = Отозвать «{ $name }»?
ui-ai-revoke-note = Ключ будет отключён навсегда, подключения клиентов разорвутся.
ui-ai-details = Сведения о ключе
ui-ai-key = Ключ доступа
ui-ai-read = Хосты, метрики, ФС, службы, контейнеры
ui-ai-run = Запуск любых команд и запись файлов от имени пользователя входа.
ui-ai-groups = Группы
ui-ai-hosts = Хосты
ui-ai-group-note = Доступ к новым хостам этой группы предоставляется автоматически.
ui-ai-groups-note = Доступ к новым хостам этих групп и подгрупп предоставляется автоматически.
ui-ai-expires-on = Истекает { $date }
ui-ai-until = До { $date }
ui-ai-run-as = Запуск любых команд и запись файлов от имени пользователя { $user }.
ui-ai-selected =
    { $n ->
        [one] Выбрано { $n }
        [few] Выбрано { $n }
        [many] Выбрано { $n }
       *[other] Выбрано { $n }
    }
ui-ai-created = Ключ доступа создан
ui-ai-once = Скопируйте ключ сейчас. После закрытия окна посмотреть его снова будет нельзя.
ui-ai-config = Конфигурация MCP
ui-ai-copy-config = Копировать конфигурацию MCP
ui-ai-copy-env = Копировать переменную окружения
ui-ai-env = Переменная окружения
ui-ai-time = Время
ui-ai-host = Хост
ui-ai-tool = Операция
ui-ai-args = Аргументы
ui-ai-result = Результат
ui-ai-duration = Время
ui-ai-note = Аргументы записываются. Вывод команд не сохраняется.
ui-ai-completed = Успешно
ui-ai-denied = Отказано
ui-ai-timeout = Тайм-аут
ui-ai-cancelled = Отменено
ui-ai-unknown = Состояние хоста неизвестно
ui-ai-failed = Ошибка
ui-ai-empty = Нет подходящих записей
ui-ai-no-keys = Нет ключей доступа
ui-ai-clear = Очистить историю
ui-ai-clear-title = Очистить всю историю вызовов?
ui-ai-clear-note = Будут удалены все вызовы и аргументы, включая скрытые фильтрами строки.
ui-ai-paused = Доступ приостановлен
ui-ai-resume = Возобновить доступ
ui-ai-resume-title = Возобновить доступ после изменения настроек хоста?
ui-ai-resume-note = Ключ «{ $key }» снова получит доступ к «{ $host }». Сначала проверьте новые настройки хоста.
ui-ai-move-title = Разрешить доступ этим ключам?
ui-ai-move-note = После добавления хостов в группу доступ к ним получат следующие ключи — { $keys }
ui-ai-move = Продолжить
ui-ai-cli-tool = Утилита командной строки
ui-ai-install-cli = Установить утилиту командной строки
ui-ai-install-skill = Установить навык
ui-ai-install-other = Выбрать каталог…
ui-ai-installed = Установлено
    .windows = Установлено. Изменения вступят в силу в новых терминалах.
ui-ai-admin = Для установки выполните команду в Терминале. Она заменит существующий файл по целевому пути.
ui-ai-overwrite-title = Заменить существующий SKILL.md?
ui-ai-overwrite-note = Файл будет перезаписан вместе со всеми вашими изменениями.
ui-ai-overwrite = Заменить
ui-ai-setup-mcp = Включите сервер MCP и создайте ключ. В окне создания скопируйте команду Claude Code или раздел config.toml для Codex.
ui-ai-setup-cli = Включите службу командной строки. Задайте ROKAN_KEY в окружении инструмента ИИ с помощью строки из окна создания ключа.
ui-ai-skill = По умолчанию установка выполняется в ~/.agents/skills/rokan/. Claude Code читает ~/.claude/skills. При необходимости укажите этот путь через «Выбрать каталог…».
    .windows = По умолчанию установка выполняется в ~\.agents\skills\rokan\. Claude Code читает ~\.claude\skills. При необходимости укажите этот путь через «Выбрать каталог…».
ui-ai-copied = Скопировано
ai-env-changed = Исходный файл изменён или недоступен. Перед перемещением в корзину импортируйте его снова.
    .windows = Исходный файл изменён или недоступен. Перед перемещением в корзину импортируйте его снова.
    .linux = Исходный файл изменён или недоступен. Перед перемещением в корзину импортируйте его снова.
ai-env-invalid-line =
    { $line ->
        [one] Ошибка присваивания переменной окружения в строке { $line }.
        [few] Ошибка присваивания переменной окружения в строке { $line }.
        [many] Ошибка присваивания переменной окружения в строке { $line }.
       *[other] Ошибка присваивания переменной окружения в строке { $line }.
    }
ai-tool-secrets = Список секретов платформ
ai-tool-secret-env = Локальный запуск с секретами
ui-ai-platform-cloudflare = Cloudflare
ui-ai-platform-aws = AWS
ui-ai-platform-spaceship = Spaceship
ui-ai-platform-github = GitHub
ui-ai-platform-other = Другое
ui-ai-secret-grant-note = Локальные команды могут читать разрешённые секреты в открытом виде. Режим чтения ограничивает удалённое выполнение.
ui-ai-secrets = Секреты платформ
ui-ai-secret-new = Новый секрет платформы
ui-ai-secret-edit = Изменить секрет платформы
ui-ai-secret-empty = Нет секретов платформ
ui-ai-secret-name-hint = От 1 до 63 строчных латинских букв, цифр или дефисов. Имя не может начинаться с дефиса.
ui-ai-secret-name = Имя
ui-ai-secret-platform = Платформа
ui-ai-secret-vars = Переменные
ui-ai-secret-keys = Разрешённые ключи доступа
ui-ai-secret-note = Заметка
ui-ai-secret-var-hint = Используйте уникальные имена из заглавных латинских букв, цифр и подчёркиваний. Начните с буквы или подчёркивания.
ui-ai-secret-var-name = Имя переменной
ui-ai-secret-value = Значение
ui-ai-secret-add-var = Добавить переменную
ui-ai-secret-show = Показать
ui-ai-secret-hide = Скрыть
ui-ai-secret-copy = Копировать
ui-ai-secret-import = Импорт из .env…
ui-ai-secret-preview = Предпросмотр переменных
ui-ai-secret-plaintext = В исходном файле остались открытые данные
ui-ai-secret-trash = Переместить в корзину
    .windows = Переместить в корзину
    .linux = Переместить в корзину
ui-ai-secret-delete = Удалить секрет
ui-ai-secret-delete-note = Все переменные секрета будут удалены безвозвратно.
ui-ai-secret-delete-title = Удалить секрет «{ $name }»?
ui-ai-secret-delete-impact = Следующие ключи потеряют доступ к секрету
ai-tool-hosts = Список хостов
ai-tool-stats = Метрики
ai-tool-ls = Содержимое каталога
ai-tool-cat = Чтение файла
ai-tool-services = Список служб
ai-tool-service-logs = Просмотр журнала службы
ai-tool-containers = Контейнеры
ai-tool-container-logs = Просмотр журнала контейнера
ai-tool-put = Запись файла
ai-unknown-tool = Неизвестный инструмент
ai-exit-code =
    { $code ->
        [one] Код выхода { $code }
        [few] Код выхода { $code }
        [many] Код выхода { $code }
       *[other] Код выхода { $code }
    }
ai-exit-unknown = Код выхода неизвестен
ui-ai-mcp-off = Включите сервер MCP для получения конфигурации MCP.
ui-ai-import-note = После импорта хостов в выбранные группы доступ к ним получат следующие ключи — { $keys }
ai-host-count =
    { $n ->
        [one] Хостов { $n }
        [few] Хостов { $n }
        [many] Хостов { $n }
       *[other] Хостов { $n }
    }
ai-duration =
    { $seconds ->
        [one] { $seconds } с
        [few] { $seconds } с
        [many] { $seconds } с
       *[other] { $seconds } с
    }
ai-reason-scope = Вне области доступа
ai-reason-locked = Заблокировано
ai-reason-ambiguous = Подходит несколько хостов
ai-reason-busy = Достигнут предел одновременных операций
ai-reason-login = Нужен интерактивный вход
ai-reason-untrusted = Нет доверия к ключу хоста
ai-reason-size = Превышен размер
ai-reason-arguments = Неверные аргументы
ai-reason-remote = Ошибка на хосте
ai-reason-internal = Внутренняя ошибка
ai-desktop = Рабочий стол
ai-desktop-none = Не разрешено
ai-desktop-view = Только просмотр
ai-desktop-control = Просмотр и управление
ai-desktop-none-note = Снимки экрана и чтение окон недоступны
ai-desktop-view-note = Снимки экрана, список окон, чтение кнопок и текста
ai-desktop-control-note = Просмотр, а также нажатия, ввод текста, открытие и закрытие окон
ai-desktop-warning = Содержимое экрана передаётся клиенту ИИ и может включать конфиденциальные данные.
ai-desktop-hosts-note = Действует только для хостов, где включено «Разрешить ИИ использовать рабочий стол»
ai-desktop-needs-run = Требуется разрешение «Команды»
ai-can-run = Запуск любых команд и запись файлов
ai-can-view-desktop = Просмотр рабочего стола: снимки экрана, чтение окон
ai-can-control-desktop = Управление рабочим столом: нажатия, ввод текста
ai-tool-windows = Список окон
ai-tool-screenshot = Снимок экрана
ai-tool-elements = Чтение интерфейса
ai-tool-wait = Ожидание изменений
ai-tool-click = Нажатие
ai-tool-type = Ввод текста
ai-tool-key = Сочетание клавиш
ai-tool-scroll = Прокрутка
ai-tool-drag = Перетаскивание
ai-tool-hover = Перемещение указателя
ai-tool-window = Управление окном
ai-tool-clipboard = Буфер обмена
ai-tool-notify = Отправка уведомления
ai-tool-desktop = Резервирование стола
ai-tool-job = Фоновая задача
ai-desktop-characters =
    { $n ->
        [one] { $n } символ
        [few] { $n } символа
        [many] { $n } символов
       *[other] { $n } символа
    }
ai-desktop-element = Кнопка
ai-desktop-elements = Элементов { $n }
ai-desktop-screen = Весь экран
ai-desktop-region = Область экрана
ai-desktop-halted = Остановлено
ai-action-open = Открытие
ai-action-front = Вывод на передний план
ai-action-move = Перемещение
ai-action-minimize = Свёртывание
ai-action-maximize = Развёртывание
ai-action-restore = Восстановление
ai-action-close = Закрытие
ai-action-read = Чтение
ai-action-write = Запись
ai-action-status = Просмотр состояния
ai-action-reserve = Резервирование
ai-action-release = Освобождение
ai-job-running = Выполняется
ai-job-stopped = Остановлена
ai-job-may-run = Команда может ещё выполняться
ai-job-lost = Соединение потеряно
ai-reason-person = Компьютер используется
ai-reason-screen-locked = Экран заблокирован
ai-reason-admin-window = Окно администратора
ai-reason-no-desktop = Нет доступа к рабочему столу
ai-reason-host-denied = Не разрешено на хосте
ai-reason-stopped = Остановлено на хосте
ai-reason-desktop-busy = Используется другим ИИ
ai-reason-admin-prompt = Ожидается подтверждение администратора
ai-reason-unreachable = Рабочий стол недоступен
ai-reason-element-gone = Элемент устарел
ai-reason-window-gone = Окно закрыто
ai-reason-window-moved = Окно перемещено
ai-reason-window-minimized = Окно свёрнуто
ai-reason-covered = Окно перекрыто
ai-reason-input-ignored = Программа не приняла ввод
ai-reason-not-responding = Программа не отвечает
ai-reason-program-missing = Программа не найдена
ai-reason-file-missing = Файл не найден
ai-reason-clipboard = Содержимое буфера защищено
ai-reason-helper = Помощник рабочего стола не запущен
ui-ai-status =
    { $keys ->
        [one] Ключей доступа { $keys } · Вызовов сегодня { $calls }
        [few] Ключей доступа { $keys } · Вызовов сегодня { $calls }
        [many] Ключей доступа { $keys } · Вызовов сегодня { $calls }
       *[other] Ключей доступа { $keys } · Вызовов сегодня { $calls }
    }

manage-needs-update = Нужно обновить агент
manage-mac-unsupported = В macOS пока недоступны управление службами, системные журналы, межсетевые экраны, безопасность, сайты и сертификаты
manage-user-unavailable = Диспетчер служб пользователя недоступен
manage-unavailable = Управляющее подключение недоступно
manage-firewall-ssh-lockout =
    { $port ->
        [one] Правило разрешает порт { $port } текущего подключения SSH. Если удаление заблокирует новые подключения, правило автоматически восстановится в течение 60 секунд.
        [few] Правило разрешает порт { $port } текущего подключения SSH. Если удаление заблокирует новые подключения, правило автоматически восстановится в течение 60 секунд.
        [many] Правило разрешает порт { $port } текущего подключения SSH. Если удаление заблокирует новые подключения, правило автоматически восстановится в течение 60 секунд.
       *[other] Правило разрешает порт { $port } текущего подключения SSH. Если удаление заблокирует новые подключения, правило автоматически восстановится в течение 60 секунд.
    }
manage-firewall-ssh-lockout-replace =
    { $port ->
        [one] Правило разрешает порт { $port } текущего подключения SSH. Если правка заблокирует новые подключения, изменения автоматически отменятся в течение 60 секунд.
        [few] Правило разрешает порт { $port } текущего подключения SSH. Если правка заблокирует новые подключения, изменения автоматически отменятся в течение 60 секунд.
        [many] Правило разрешает порт { $port } текущего подключения SSH. Если правка заблокирует новые подключения, изменения автоматически отменятся в течение 60 секунд.
       *[other] Правило разрешает порт { $port } текущего подключения SSH. Если правка заблокирует новые подключения, изменения автоматически отменятся в течение 60 секунд.
    }
manage-firewall-reverted = Изменение отменено, так как не удалось установить новое подключение SSH к хосту.
manage-firewall-reverted-others = Новое подключение SSH к хосту не удалось. Это и другие изменения, внесённые за это время, отменены.
manage-firewall-revert-failed = Не удалось восстановить правила межсетевого экрана. Не закрывайте подключение и проверьте настройки экрана.
manage-firewall-not-applied = Изменения межсетевого экрана не применены.
manage-firewall-conflict = Правила межсетевого экрана изменились. Обновите список.
manage-firewall-invalid = Неверное правило межсетевого экрана или запрос.
manage-firewall-add = Добавить правило
manage-firewall-replace = Изменить правило
manage-firewall-delete = Удалить правило
manage-firewall-enable = Включить межсетевой экран
manage-firewall-disable = Отключить межсетевой экран
manage-firewall-retry = Повторить откат
manage-firewall-allow = Разрешить
manage-firewall-deny = Запретить
manage-firewall-reject = Отклонить
manage-firewall-limit = Ограничить
manage-firewall-drop = Отбросить
manage-firewall-all = Все
manage-firewall-source = Источник { $source }
manage-firewall-scan = Источник сканирования
manage-firewall-database = Внутренняя база данных
manage-firewall-backup-ssh = Запасной порт SSH
manage-busy = Агент занят
ui-manage-binary-log = Двоичный файл нельзя отобразить.
manage-timeout = Время операции истекло
manage-invalid = Неверное расписание или запрос
manage-conflict = Задания изменились. Для продолжения обновите список.
manage-changed = Состояние хоста изменилось. Обновите страницу.
manage-not-found = Элемент не найден
manage-start = Пуск
manage-stop = Остановить
manage-restart = Перезапустить
manage-reload = Перезагрузить
manage-enable = Включить
manage-disable = Отключить
manage-field-newline = Команды и комментарии не могут содержать переносы строк
manage-enable-timer = Включить таймер
manage-disable-timer = Отключить таймер
manage-run = Запустить один раз
manage-save = Сохранить задание
manage-rollback = Вернуться к этой версии…
manage-sync-orders = Синхронизация заказов
activity-management-done = { $name } · { $action } · { $target } · Завершено
activity-management-failed = { $name } · { $action } · { $target } · Ошибка

ui-manage-services = Службы
ui-manage-cron = Задания
ui-manage-logs = Логи
ui-manage-all = Все
ui-manage-checking = Проверка агента…
manage-last-connected = Последнее подключение { $when }. Подключитесь для управления службами, заданиями и журналами.
manage-denied = У этой учётной записи пока нет доступа к агенту
manage-denied-note = Агент на { $name } установлен другой учётной записью. Предоставьте этой записи доступ к странице управления.
manage-no-init = На { $name } нет systemd. Установка агента и управление недоступны.
manage-not-connected = Нет связи с { $name }
manage-not-installed = На { $name } не установлен агент
manage-mac-install-note = Агент позволяет следить за этим Mac, управлять заданиями и просматривать файлы журналов.
manage-install-note = Агент управляет службами, заданиями и журналами.
ui-manage-install = Установить агент
manage-unsupported = Хост не поддерживает агент
manage-terminal = Открыть терминал
manage-connect = Подключиться
ui-manage-running = Работает
ui-manage-failed = Ошибка
ui-manage-stopped = Остановлен
ui-manage-exited = Завершено
ui-manage-enabled = Включено
ui-manage-disabled = Выкл.
ui-manage-paused = Пауза
ui-manage-static = Статический
ui-manage-manual = Вручную
ui-manage-search-services = Поиск служб
ui-manage-refresh = Обновлять каждые 5 с
ui-manage-name = Имя
ui-manage-status = Статус
ui-manage-startup = Автозапуск
ui-manage-description = Описание
ui-manage-system-services = Системные службы
ui-manage-user-services = Службы пользователя
ui-manage-stop-title = Остановить «{ $unit }»?
ui-manage-stop-service = Остановить службу
ui-manage-disconnect-warning = Возможен разрыв связи
ui-manage-ssh-stop-note = { $name } перестанет принимать новые подключения SSH. Для восстановления нужен доступ к консоли хоста.
ui-manage-main-process = Основной процесс
ui-manage-started = Время запуска
ui-manage-memory = Память
ui-manage-unit-file = Файл юнита
ui-manage-recent = Последние
ui-manage-view-logs = К журналу
ui-manage-search-command = Поиск команд
ui-manage-new = Новое задание
manage-cron-minute = минуты
manage-cron-hour = часы
manage-cron-day = день месяца
manage-cron-month = месяц
manage-cron-weekday = день недели
manage-cron-zero-step =
    { $index ->
        [one] В поле { $index } ({ $name }) нужен положительный шаг. Сейчас задано { $value }.
        [few] В поле { $index } ({ $name }) нужен положительный шаг. Сейчас задано { $value }.
        [many] В поле { $index } ({ $name }) нужен положительный шаг. Сейчас задано { $value }.
       *[other] В поле { $index } ({ $name }) нужен положительный шаг. Сейчас задано { $value }.
    }
manage-cron-reversed =
    { $index ->
        [one] В поле { $index } ({ $name }) границы диапазона { $value } перепутаны.
        [few] В поле { $index } ({ $name }) границы диапазона { $value } перепутаны.
        [many] В поле { $index } ({ $name }) границы диапазона { $value } перепутаны.
       *[other] В поле { $index } ({ $name }) границы диапазона { $value } перепутаны.
    }
manage-cron-range =
    { $index ->
        [one] Поле { $index } ({ $name }) должно быть в диапазоне { $range }. Сейчас задано { $value }.
        [few] Поле { $index } ({ $name }) должно быть в диапазоне { $range }. Сейчас задано { $value }.
        [many] Поле { $index } ({ $name }) должно быть в диапазоне { $range }. Сейчас задано { $value }.
       *[other] Поле { $index } ({ $name }) должно быть в диапазоне { $range }. Сейчас задано { $value }.
    }
ui-manage-failed-action = Ошибка операции «{ $action }»
ui-manage-user-cron = crontab текущего пользователя { $user }
ui-manage-root-cron = crontab пользователя root
ui-manage-last-change = Последнее изменение в Rokan — { $time }
ui-manage-tomorrow = Завтра
ui-manage-journal-loaded =
    { $count ->
        [one] Последние строки ({ $count }) · Прокрутите вверх для просмотра предыдущих
        [few] Последние строки ({ $count }) · Прокрутите вверх для просмотра предыдущих
        [many] Последние строки ({ $count }) · Прокрутите вверх для просмотра предыдущих
       *[other] Последние строки ({ $count }) · Прокрутите вверх для просмотра предыдущих
    }
ui-manage-file-loaded = Загружено с конца { $size } · Прокрутите вверх для просмотра начала
ui-manage-edit = Изменить задание
ui-manage-pause = Приостановить
ui-manage-resume = Возобновить
ui-manage-delete = Удалить задание
manage-every-minutes =
    { $n ->
        [one] Раз в { $n } минуту
        [few] Раз в { $n } минуты
        [many] Раз в { $n } минут
       *[other] Раз в { $n } минуты
    }
manage-every-hours =
    { $n ->
        [one] Интервал — { $n } час, минута запуска — { $minute }
        [few] Интервал — { $n } часа, минута запуска — { $minute }
        [many] Интервал — { $n } часов, минута запуска — { $minute }
       *[other] Интервал — { $n } часа, минута запуска — { $minute }
    }
manage-daily = Ежедневно в { $time }
manage-weekly = { $days } в { $time }
manage-monthly =
    { $day ->
        [one] Ежемесячно { $day }-го числа в { $time }
        [few] Ежемесячно { $day }-го числа в { $time }
        [many] Ежемесячно { $day }-го числа в { $time }
       *[other] Ежемесячно { $day }-го числа в { $time }
    }
manage-yearly = Ежегодно 1 января в 00:00
manage-reboot = При запуске
manage-day-range = { $start }–{ $end }
list-separator = { ", " }
manage-sun = Вс
manage-mon = Пн
manage-tue = Вт
manage-wed = Ср
manage-thu = Чт
manage-fri = Пт
manage-sat = Сб
ui-manage-frequency = Частота
ui-manage-minutes = По минутам
ui-manage-hours = По часам
ui-manage-every = Каждые
ui-manage-unit-minutes = мин
ui-manage-unit-hours = ч
ui-manage-daily = Ежедневно
ui-manage-weekly = Еженедельно
ui-manage-monthly = Ежемесячно
ui-manage-yearly = Ежегодно (1 января в 00:00)
ui-manage-custom-frequency = Своё расписание
ui-manage-minute = Минута
ui-manage-day = День месяца
ui-manage-time = Время
ui-manage-weekdays = Дни недели
ui-manage-expression = Выражение расписания
ui-manage-expression-hint = Минута час день месяц день недели или @reboot, @hourly, @daily, @weekly, @monthly, @yearly
ui-manage-expression-error = Неверное выражение расписания
ui-manage-command = Команда
ui-manage-user = Логин
ui-manage-current-user = Текущий пользователь
ui-manage-next = Следующий запуск
ui-manage-next-three = Ближайшие 3 запуска
ui-manage-timers = Таймеры systemd
ui-manage-last-result = Последний результат
ui-manage-related-service = Связанная служба
ui-manage-schedule = Расписание
ui-manage-source = Источник
ui-manage-comment = Комментарий
ui-manage-comment-hint = На предыдущей строке, начинается с #
ui-manage-save-note = Автоматическая копия crontab перед сохранением
ui-manage-backups = Копии и откат
ui-manage-backup-time = Время создания копии
ui-manage-changes = Изменение числа строк
ui-manage-backup-note = Хранятся последние 5 копий. Перед каждым сохранением и откатом создаётся копия текущего содержимого.
ui-manage-journal = Журнал
ui-manage-log-files = Файлы журналов
ui-manage-all-services = Все службы
ui-manage-all-levels = Все уровни
ui-manage-quarter-hour = 15 мин
ui-manage-hour = 1 ч
ui-manage-today = Сегодня
ui-manage-custom = Свой интервал…
ui-manage-keyword = Фильтр по ключевому слову
ui-manage-follow = Следить за журналом
ui-manage-earlier = Загрузить предыдущие записи
ui-manage-filter-file = Фильтр по имени файла
ui-manage-size = Размер
ui-manage-modified = Изменён
ui-manage-compressed = Сжат
ui-manage-no-read = Нет прав на чтение
ui-manage-compressed-hint = Сжатые файлы после ротации видны в списке, но открыть их пока нельзя.
manage-connect-note = Для управления службами, заданиями и журналами нужно подключение.
ui-manage-journal-empty = Нет записей за этот период с выбранным уровнем
manage-unsupported-note = Агент недоступен для этого подключения. Возможно, на хосте отключён проброс SSH или система не поддерживается.
ui-manage-restart-title = Перезапустить «{ $unit }»?
ui-manage-disable-title = Отключить автозапуск «{ $unit }»?
ui-manage-stop-note = Служба будет недоступна до следующего запуска. Настройки запуска не изменятся.
ui-manage-nginx-note = Сайты и обратные прокси nginx будут недоступны до следующего запуска. Настройки запуска не изменятся.
ui-manage-restart-note = Перезапуск службы может ненадолго прервать текущие подключения.
ui-manage-disable-note = Служба больше не будет запускаться при загрузке. Текущее состояние не изменится.
ui-manage-restart-service = Перезапустить службу
ui-manage-disable-service = Отключить автозапуск
ui-manage-delete-title = Удалить это задание?
ui-manage-rollback-title = Восстановить копию от { $time }?
ui-manage-restore = Откатить
ui-manage-truncated = Частичные результаты
ui-manage-file-gap = Журнал изменён или записи пропущены. Данные загружены заново с конца.
ui-manage-gap = Часть записей пропущена. Обновите журнал.
ui-manage-since = С
ui-manage-until = По
ui-manage-previous = Предыдущее совпадение
ui-manage-next-match = Следующее совпадение
ui-manage-load-error = Ошибка чтения
ui-manage-no-backups = Нет копий
ui-manage-end-follow = Не отслеживать
ui-manage-search-file = Поиск в файле

bench-title = Тест производительности
bench-local = Этот Mac
    .windows = Этот компьютер
    .linux = Этот компьютер
bench-host = Хост
bench-single = CPU, одно ядро
bench-multi = CPU, все ядра
bench-memory = Память
bench-disk = Диск
bench-write = Посл. запись
bench-read = Посл. чтение
bench-random = Случ. чтение 4 КиБ
bench-net-down = Скачивание
bench-net-up = Отправка
bench-latency = Задержка
bench-latency-timeout = Тайм-аут
bench-net-dns = Ошибка · Сбой DNS
bench-net-connect = Ошибка · Нет связи
bench-net-tls = Ошибка · Сбой согласования TLS
bench-net-http = Ошибка · Неверный ответ HTTP
bench-net-timeout = Ошибка · Тайм-аут
bench-net-unsupported = Ошибка · Тест сети недоступен
bench-region-cf = Ближайший Cloudflare
bench-region-us-west = Запад США
bench-region-us-east = Восток США
bench-region-eu = Франкфурт
bench-region-tokyo = Токио
bench-region-singapore = Сингапур
bench-region-hongkong = Гонконг
bench-region-hangzhou = Ханчжоу
bench-region-beijing = Пекин
bench-region-shenzhen = Шэньчжэнь
bench-skip-file-limit = Пропущено из-за превышения лимита размера файла для процесса
bench-skip-space-short = Пропуск · Нет места
bench-skip-memory-short = Пропуск · RAM-диск
bench-skip-overlay-short = Пропуск · Overlay
bench-skip-network-short = Пропуск · Сеть
bench-skip-unwritable-short = Пропуск · Только чтение
bench-skip-file-limit-short = Пропуск · Лимит файла
bench-skip-space = Пропущено из-за нехватки места
bench-skip-memory = Пропущено — диск в оперативной памяти
bench-skip-overlay = Пропущено — каталог в файловой системе overlay
bench-skip-network = Пропущено — каталог на сетевом томе или FUSE
bench-skip-unwritable = Пропущено — каталог недоступен для записи
bench-busy = На хосте уже идёт тест производительности.
bench-failed = Не удалось завершить тест производительности.
bench-save-failed = Не удалось сохранить результат теста.
bench-cpu-parts =
    { $integer ->
        [one] Целые числа { $integer } · Deflate { $deflate } · SHA-256 { $sha } · Матрицы { $matrix }
        [few] Целые числа { $integer } · Deflate { $deflate } · SHA-256 { $sha } · Матрицы { $matrix }
        [many] Целые числа { $integer } · Deflate { $deflate } · SHA-256 { $sha } · Матрицы { $matrix }
       *[other] Целые числа { $integer } · Deflate { $deflate } · SHA-256 { $sha } · Матрицы { $matrix }
    }
bench-logical =
    { $count ->
        [one] Логических ядер { $count }
        [few] Логических ядер { $count }
        [many] Логических ядер { $count }
       *[other] Логических ядер { $count }
    }
ui-bench-open = Запустить тест…
ui-bench-compare = Сравнить…
ui-bench-runs =
    { $count ->
        [one] { $count }
        [few] { $count }
        [many] { $count }
       *[other] { $count }
    }
ui-bench-running = Идёт тест
ui-bench-unsupported = Тест недоступен в этой ОС
ui-bench-install = Для теста установите агент
ui-bench-offline = Подключитесь для теста
ui-bench-old = Старая
ui-bench-single =
    { $score ->
        [one] 1 ядро { $score }
        [few] 1 ядро { $score }
        [many] 1 ядро { $score }
       *[other] 1 ядро { $score }
    }
ui-bench-multi =
    { $score ->
        [one] Все { $score }
        [few] Все { $score }
        [many] Все { $score }
       *[other] Все { $score }
    }
ui-bench-title = Тест производительности { $name }
ui-bench-warning = Около 20 секунд нагрузка на CPU и диск будет максимальной. Службы могут замедлиться. Тест диска запишет временный файл размером 256 МБ, затем удалит его.
ui-bench-items = Тесты
ui-bench-warning-net = Около 35 секунд нагрузка на CPU и диск будет максимальной. Службы могут замедлиться. Тест диска запишет и удалит временный файл размером 256 МБ. Тест сети подключится к сервису проверки скорости Cloudflare и нескольким региональным тестовым серверам.
ui-bench-latency = Задержка (медиана 3 подключений TCP)
ui-bench-latency-region = Пинг · { $region }
ui-bench-latency-cf = Задержка · Cloudflare
ui-bench-dir = Каталог для теста диска
ui-bench-dir-note = Выберите каталог на проверяемом диске
ui-bench-free = Свободно { $size }
ui-bench-start = Начать тест
ui-bench-stop = Отменить тест
ui-bench-wait = Ожидание
ui-bench-complete = Готово
ui-bench-progress =
    { $seconds ->
        [one] Осталось около { $seconds } с · Мониторинг продолжается, оповещения хоста приостановлены
        [few] Осталось около { $seconds } с · Мониторинг продолжается, оповещения хоста приостановлены
        [many] Осталось около { $seconds } с · Мониторинг продолжается, оповещения хоста приостановлены
       *[other] Осталось около { $seconds } с · Мониторинг продолжается, оповещения хоста приостановлены
    }
ui-bench-result = Результаты теста · { $name }
ui-bench-version = Версия оценки { $version }
ui-bench-item = Тест
ui-bench-current = Сейчас
ui-bench-previous = Ранее
ui-bench-change = Изменение
ui-bench-ratio = Ускорение
ui-bench-excluded = Результат от { $date } исключён из-за другой версии оценки.
ui-bench-copy = Копировать как текст
ui-bench-comparison = Сравнение тестов
ui-bench-hosts =
    { $count ->
        [one] Хостов { $count }
        [few] Хостов { $count }
        [many] Хостов { $count }
       *[other] Хостов { $count }
    }
ui-bench-mismatch = Старая версия оценки
ui-bench-empty = Нет результатов
ui-bench-latest = Сравниваются только последние результаты с версией оценки { $version }.
ui-bench-rerun = Для сравнения повторите тест на хостах с другой версией оценки.

manage-cert-renew = Продлить
manage-cert-test = Проверить продление
manage-cert-force = Продлить принудительно
manage-cert-renewed = Сертификат продлён.
manage-cert-renewed-days =
    { $days ->
        [one] Сертификат продлён. Новый сертификат истекает через { $days } день.
        [few] Сертификат продлён. Новый сертификат истекает через { $days } дня.
        [many] Сертификат продлён. Новый сертификат истекает через { $days } дней.
       *[other] Сертификат продлён. Новый сертификат истекает через { $days } дня.
    }
manage-cert-not-due = Срок продления сертификата ещё не наступил.
manage-cert-passed = Проверка продления пройдена.
manage-cert-exit =
    { $code ->
        [one] Ошибка продления (код выхода { $code }).
        [few] Ошибка продления (код выхода { $code }).
        [many] Ошибка продления (код выхода { $code }).
       *[other] Ошибка продления (код выхода { $code }).
    }
manage-cert-failed = Ошибка продления.
manage-cert-timeout =
    Продление остановлено по тайм-ауту через 10 минут.
    Если для сертификата заданы хуки, проверьте, что затронутые службы снова работают.
manage-cert-reloaded = Конфигурация nginx перечитана. Сайт использует новый сертификат.
manage-cert-not-running = nginx не запущен. При следующем запуске он применит новый сертификат.
manage-cert-reload-failed = Ошибка перечитывания конфигурации nginx — { $reason }. Сайт использует старый сертификат. Проверьте настройки nginx и перечитайте их в разделе «Службы».
cert-alert-soon =
    { $days ->
        [one] Сертификат { $domain } истекает через { $days } день.
        [few] Сертификат { $domain } истекает через { $days } дня.
        [many] Сертификат { $domain } истекает через { $days } дней.
       *[other] Сертификат { $domain } истекает через { $days } дня.
    }
cert-alert-expired = Срок действия сертификата { $domain } истёк.
ui-cert-hooks-note = При продлении запускаются хуки сертификата. Возможен краткий перерыв в работе сайта.
ui-cert-standalone-note = Для автономной проверки нужен свободный порт. При продлении возможен краткий перерыв в работе сайта.
ui-cert-unmanaged = Сертификат вне управления certbot. Продлить его здесь нельзя.
ui-cert-missing = На хосте нет исполняемого файла certbot. Продление недоступно.
ui-cert-notice = Оповещения об истечении сертификатов

ui-fw = Межсетевой экран
ui-fw-action = Действие
ui-fw-listener = Слушатель
ui-fw-any = Любой
ui-fw-current = Текущее подключение
ui-fw-raw = Оригинал
ui-fw-zone = Зона по умолчанию { $zone }
ui-fw-policy = По умолчанию · Входящие { $incoming } · Исходящие { $outgoing }
ui-fw-order = Правила проверяются по порядку до первого совпадения.
ui-fw-docker = Эти правила не ограничивают порты, опубликованные Docker.
ui-fw-cloud = Облачные группы безопасности и правила вышестоящего маршрутизатора не показаны.
ui-fw-missing-detail = Rokan управляет портами через эти межсетевые экраны без прямых изменений nftables или iptables. После установки экран остаётся выключенным.
ui-fw-zones =
    { $count ->
        [one] Другие активные зоны ({ $count }) — { $zones }. Здесь доступна только зона по умолчанию.
        [few] Другие активные зоны ({ $count }) — { $zones }. Здесь доступна только зона по умолчанию.
        [many] Другие активные зоны ({ $count }) — { $zones }. Здесь доступна только зона по умолчанию.
       *[other] Другие активные зоны ({ $count }) — { $zones }. Здесь доступна только зона по умолчанию.
    }
ui-fw-masquerade = Маскарадинг включён и здесь не настраивается.
ui-fw-sources = Привязки источников к зоне здесь не настраиваются.
ui-fw-interfaces = Привязки сетевых интерфейсов к зоне здесь не настраиваются.
ui-fw-differs = Из-за временных правил текущая конфигурация отличается от постоянной.
ui-fw-differs-detail = Показаны текущие правила. Изменения применяются к обеим конфигурациям.
ui-fw-builtins = Встроенными цепочками хоста управляет ufw.
ui-fw-builtins-detail = При откате, включении или отключении межсетевого экрана правила других программ будут удалены.
ui-fw-stopped = firewalld не запущен. Правила не действуют.
ui-fw-stopped-detail = Пока firewalld остановлен, правила прочитать нельзя.
ui-fw-off = Отключено. Следующие правила не действуют.
ui-fw-verifying = Проверка подключения…
ui-fw-verifying-detail = { $change }. До завершения проверки другие изменения невозможны.
ui-fw-change = { $action } «{ $rule }»
ui-fw-reverted = Не применено — { $change }.
ui-fw-auto = Последнее изменение не подтверждено за 60 секунд и автоматически отменено.
ui-fw-unconfirmed = Последнее изменение отменено до подтверждения.
ui-fw-others = Другие изменения за это время также отменены.
ui-fw-unrestored = Последнее изменение межсетевого экрана не отменено.
ui-fw-failed-detail = Текущие правила могут блокировать новые подключения. Не закрывайте текущее подключение. Проверьте правила в терминале или консоли хоста.
ui-fw-enable = Включить…
ui-fw-disable = Отключить…
ui-fw-edit = Изменить…
ui-fw-delete = Удалить…
ui-fw-add = Добавить
ui-fw-port-empty = Пусто — все порты
ui-fw-port-hint = Порт, диапазон (8000:8010) или список (80,443)
ui-fw-port-error = Укажите до 15 портов от 1 до 65535.
ui-fw-range-error = Первый порт должен быть меньше последнего.
ui-fw-source = Источник
ui-fw-source-empty = Пусто — любой источник
ui-fw-source-hint = Адрес или сеть, например 203.0.113.45 или 10.0.0.0/8. Пусто — любой источник.
ui-fw-source-error = Неверный адрес или сеть.
ui-fw-position = Позиция
ui-fw-first = В начале
ui-fw-last = В конце
ui-fw-position-hint = Действует первое совпавшее правило. По умолчанию запрет, отклонение с ответом и ограничение идут первыми.
ui-fw-edit-hint = Изменённое правило займёт эту позицию.
ui-fw-optional = Необязательно
ui-fw-comment-error = Комментарий не может начинаться с дефиса или содержать кавычки и обратные косые черты.
ui-fw-comment-length = До 80 символов без управляющих знаков.
ui-fw-verify-hint = После применения проверяется SSH. Если подключиться не удастся, изменение будет отменено.
ui-fw-delete-title = Удалить это правило?
ui-fw-any-source = Любой источник
ui-fw-summary = { $rule }.
ui-fw-delete-allow = { $rule }. Удаление правила закроет этим источникам доступ к порту.
ui-fw-delete-other = { $rule }. Правило больше не будет ограничивать доступ.
ui-fw-edit-title = Сохранить изменение?
ui-fw-force-delete = Всё равно удалить
ui-fw-force-edit = Всё равно изменить
ui-fw-disable-title = Отключить межсетевой экран на { $host }?
ui-fw-disable-detail = Эти правила перестанут ограничивать порты. Правила сохранятся, их можно включить снова в любое время.
ui-fw-firewalld-disable-detail = После отключения firewalld ограничения портов по этим правилам снимутся. Постоянные настройки сохранятся, временные правила будут потеряны.
ui-fw-enable-title = Включить межсетевой экран на { $host }?
ui-fw-enable-detail =
    { $count ->
        [one] Извне будут доступны только разрешённые порты. Правил сейчас — { $count }.
        [few] Извне будут доступны только разрешённые порты. Правил сейчас — { $count }.
        [many] Извне будут доступны только разрешённые порты. Правил сейчас — { $count }.
       *[other] Извне будут доступны только разрешённые порты. Правил сейчас — { $count }.
    }
ui-fw-enable-missing =
    { $port ->
        [one] Извне будут доступны только разрешённые порты. Сейчас нет правила, разрешающего порт SSH { $port }.
        [few] Извне будут доступны только разрешённые порты. Сейчас нет правила, разрешающего порт SSH { $port }.
        [many] Извне будут доступны только разрешённые порты. Сейчас нет правила, разрешающего порт SSH { $port }.
       *[other] Извне будут доступны только разрешённые порты. Сейчас нет правила, разрешающего порт SSH { $port }.
    }
ui-fw-enable-unknown = Извне будут доступны только разрешённые порты. Порт SSH определить не удалось. Проверьте разрешающее правило. При сбое подключения изменение отменится автоматически.
ui-fw-enable-firewalld = Подключения будет фильтровать постоянная конфигурация firewalld. Если порт SSH окажется заблокирован, изменение отменится автоматически в течение 60 секунд.
ui-fw-allow-ssh =
    { $port ->
        [one] Также разрешить порт SSH { $port } (TCP)
        [few] Также разрешить порт SSH { $port } (TCP)
        [many] Также разрешить порт SSH { $port } (TCP)
       *[other] Также разрешить порт SSH { $port } (TCP)
    }
ui-certs = Сертиф.
ui-cert-notice-hint = Ежедневно проверять сертификаты подключённого хоста и предупреждать о скором истечении срока.
ui-cert-daily = Ежедневная проверка срока
ui-cert-attention = Требует внимания
ui-cert-search = Поиск доменов
ui-cert-nginx = Конфигурация nginx /etc/nginx/nginx.conf
ui-cert-domains = Домены
ui-cert-expiry = Истекает
ui-cert-issuer = Издатель
ui-cert-both = Оба
ui-cert-days =
    { $days ->
        [one] { $days } дн.
        [few] { $days } дн.
        [many] { $days } дн.
       *[other] { $days } дн.
    }
ui-cert-left =
    { $days ->
        [one] Истекает через { $days } дн.
        [few] Истекает через { $days } дн.
        [many] Истекает через { $days } дн.
       *[other] Истекает через { $days } дн.
    }
ui-cert-expired = Срок истёк
ui-cert-overdue =
    { $days ->
        [one] Истёк { $days } дн. назад
        [few] Истёк { $days } дн. назад
        [many] Истёк { $days } дн. назад
       *[other] Истёк { $days } дн. назад
    }
ui-cert-soon = Истекает
ui-cert-urgent = Срочно
ui-cert-future = Ещё не действует
ui-cert-valid = Срок действия
ui-cert-auto = Автопродление
ui-cert-no-job = Задание не найдено
ui-cert-impossible = Недоступно · Ручная проверка без хука аутентификации
ui-cert-serial = Серийный номер
ui-cert-fingerprint = Отпечаток SHA-256
ui-cert-sites = Сайты с этим сертификатом
ui-cert-global = Глобально
ui-cert-sites-note = Из конфигурации nginx
ui-cert-unreadable = Ошибка чтения
ui-cert-upload-time = Загружен
ui-cert-file = Сертификат
ui-cert-auth = Способ проверки
ui-cert-plugin = Модуль nginx
ui-cert-hooks = Хуки
ui-cert-no-test = Сертификат выдан другим центром ({ $issuer }). Проверка продления недоступна.
ui-cert-empty = Сертификаты не найдены
ui-cert-empty-detail = Проверены каталог certbot (/etc/letsencrypt) и сертификаты из конфигурации nginx.
ui-cert-nginx-error = Не удалось прочитать конфигурацию nginx. Указанные в ней сертификаты не показаны.
ui-cert-line =
    { $line ->
        [one] { $file }, строка { $line } — { $reason }
        [few] { $file }, строка { $line } — { $reason }
        [many] { $file }, строка { $line } — { $reason }
       *[other] { $file }, строка { $line } — { $reason }
    }
manage-cert-syntax = Ошибка синтаксиса конфигурации
manage-cert-many = Слишком много файлов конфигурации
manage-cert-deep = Слишком глубокая вложенность конфигурации
manage-cert-large = Файл слишком велик
ui-cert-regular = Это не обычный файл
ui-cert-invalid = Это не файл сертификата
manage-cert-unreadable = Не удалось прочитать файл
ui-cert-trouble = Ошибка чтения — { $reason }
ui-cert-renewing = Продление…
ui-cert-running = Продление на хосте продолжится после ухода со страницы или отключения.
ui-cert-refresh-failed = Не удалось обновить список сертификатов — { $reason }.
ui-cert-interrupted = Продление прервано. Результат неизвестен.
ui-cert-reattach = Вернуться к продлению
ui-cert-force = Продлить принудительно…
ui-cert-truncated = Ранний вывод пропущен. Показаны только последние данные.
ui-cert-force-title = Принудительно продлить «{ $name }»?
ui-cert-force-detail =
    { $days ->
        [one] Сертификат истекает через { $days } дн. Центры сертификации ограничивают запросы для одного набора доменов. Повторные принудительные продления могут временно отклоняться.
        [few] Сертификат истекает через { $days } дн. Центры сертификации ограничивают запросы для одного набора доменов. Повторные принудительные продления могут временно отклоняться.
        [many] Сертификат истекает через { $days } дн. Центры сертификации ограничивают запросы для одного набора доменов. Повторные принудительные продления могут временно отклоняться.
       *[other] Сертификат истекает через { $days } дн. Центры сертификации ограничивают запросы для одного набора доменов. Повторные принудительные продления могут временно отклоняться.
    }

manage-site-name = От 1 до 63 строчных латинских букв, цифр, точек или дефисов. Начните с буквы или цифры.
manage-site-name-taken = Имя сайта или файла конфигурации уже занято.
manage-site-domains = Укажите хотя бы один домен.
manage-site-domain = «{ $value }» — неверный домен.
manage-site-domain-taken =
    { $port ->
        [one] { $domain }:{ $port } уже используется сайтом { $site }.
        [few] { $domain }:{ $port } уже используется сайтом { $site }.
        [many] { $domain }:{ $port } уже используется сайтом { $site }.
       *[other] { $domain }:{ $port } уже используется сайтом { $site }.
    }
manage-site-listen = Включите HTTP или HTTPS. Для обоих протоколов укажите разные порты.
manage-site-port = Введите порт от 1 до 65535.
manage-site-port-busy =
    { $port ->
        [one] Порт { $port } прослушивает { $process }. nginx не может его использовать.
        [few] Порт { $port } прослушивает { $process }. nginx не может его использовать.
        [many] Порт { $port } прослушивает { $process }. nginx не может его использовать.
       *[other] Порт { $port } прослушивает { $process }. nginx не может его использовать.
    }
manage-site-proxies = Проверьте правила пересылки для этого типа сайта.
manage-site-path = Неверный путь «{ $value }». Начните путь с /.
manage-site-path-repeated = Путь «{ $value }» повторяется.
manage-site-target = Введите корректный адрес, начинающийся с http:// или https://.
manage-site-root = Введите абсолютный путь вне защищённых каталогов.
manage-site-root-missing = Каталог сайта не существует.
manage-site-index = Укажите хотя бы одно имя файла без косых черт.
manage-site-redirect = Проверьте настройки перенаправления для этого типа сайта.
manage-site-user = Имя пользователя «{ $value }» неверно или уже занято.
manage-site-user-password = Введите пароль для { $value }.
manage-site-no-worker = Не удалось определить группу рабочих процессов nginx. Включить доступ по паролю нельзя.
manage-site-limit = Укажите частоту от 1 до 10000 и размер всплеска от 0 до 10000.
manage-site-custom = Размер своей конфигурации не должен превышать 16 КиБ.
manage-site-cert = Нет сертификата или его закрытого ключа. Выберите другой сертификат.
manage-site-no-directory = Основная конфигурация не включает conf.d или sites-enabled. Создание сайтов недоступно.
manage-site-too-many = Допускается до 100 доменов и до 50 правил пересылки, перенаправлений и пользователей каждого вида.
manage-site-rejected = Конфигурация не прошла проверку. Изменения отменены.
manage-site-broken = Текущая конфигурация nginx не прошла проверку. До исправления правки через форму недоступны.
manage-site-reload-failed = nginx не смог перечитать конфигурацию. Изменения отменены.
manage-site-restore-failed = Не удалось восстановить конфигурацию nginx. Проверьте файлы и повторите попытку.
manage-site-invalid = Проверьте настройки сайта.
manage-cert-invalid = Не удалось сохранить сертификат.
manage-cert-chain = Не удалось разобрать цепочку сертификатов. Проверьте формат PEM.
manage-cert-order = Нарушен порядок цепочки. После каждого сертификата должен идти сертификат его издателя.
manage-cert-expired = Срок действия сертификата истёк.
manage-cert-not-yet-valid = Срок действия сертификата ещё не начался.
manage-cert-key = Не удалось разобрать закрытый ключ.
manage-cert-key-encrypted = Сначала снимите парольную фразу с закрытого ключа.
manage-cert-key-kind = Тип закрытого ключа не поддерживается. Используйте RSA или ECDSA (P-256 либо P-384).
manage-cert-mismatch = Закрытый ключ не соответствует сертификату.
manage-cert-uncovered = Новый сертификат не охватывает { $domains }. Браузеры покажут ошибку сертификата.
manage-cert-in-use = Сначала смените сертификат или отключите HTTPS на использующих его сайтах — { $sites }
manage-cert-incomplete = Конфигурация nginx прочитана не полностью. Сертификат может использоваться.
manage-cert-delete-blocked = Не удалось удалить сертификат.
manage-cert-too-large = Файл больше 64 КиБ. Его нельзя использовать как сертификат или закрытый ключ.
manage-site-proxy = Прокси
manage-site-static = Статический
manage-site-redirect-type = Редирект
manage-site-manual = Вручную
manage-site-enabled = Включено
manage-site-disabled = Отключено
manage-site-edited = Изменено
manage-site-missing = Конфигурация удалена
manage-site-unloaded = Не загружено
manage-site-applied = Применено.
manage-site-not-running = nginx не запущен. Изменения вступят в силу при следующем запуске.
manage-site-saved-invalid = Сохранено. Конфигурация по-прежнему не проходит проверку.
manage-site-restored = Последнее изменение прервано и автоматически отменено.
manage-site-stopped = nginx не запущен. Сайты недоступны.
manage-site-selinux = SELinux запрещает nginx подключаться к внутренним сервисам. Обратные прокси вернут ошибку 502.
manage-site-incomplete =
    { $line ->
        [one] Не удалось прочитать всю конфигурацию nginx. { $file }, строка { $line } — { $reason }.
        [few] Не удалось прочитать всю конфигурацию nginx. { $file }, строка { $line } — { $reason }.
        [many] Не удалось прочитать всю конфигурацию nginx. { $file }, строка { $line } — { $reason }.
       *[other] Не удалось прочитать всю конфигурацию nginx. { $file }, строка { $line } — { $reason }.
    }
manage-site-other-config = Хост использует { $path }. Rokan управляет только nginx под systemd с конфигурацией /etc/nginx/nginx.conf.
manage-site-no-binary = Исполняемый файл nginx не найден. Сайты доступны только для чтения.
manage-site-unknown = Состояние nginx.service неизвестно. Сайты доступны только для чтения.
manage-site-create = Создать сайт
manage-stats-settings-save = Сохранить настройки статистики
manage-site-save = Изменить сайт
manage-site-enable = Включить сайт
manage-site-disable = Отключить сайт
manage-site-delete = Удалить сайт
manage-site-version = Восстановить версию сайта
manage-site-overwrite = Перезаписать конфигурацию
manage-site-detach = Перейти к ручной настройке
manage-site-file-write = Изменить конфигурацию
manage-site-restore = Повторить восстановление конфигурации
manage-cert-upload = Загрузить сертификат
manage-cert-replace = Заменить сертификат
manage-cert-delete = Удалить сертификат
manage-nginx-install = Установить nginx
manage-selinux-allow = Разрешить nginx доступ к внутренним сервисам

agent-uninstall-sites =
    { $sites ->
        [one] Сайты Rokan ({ $sites }) и сертификаты ({ $certs }) останутся на хосте и продолжат работать. Для управления ими снова установите агент.
        [few] Сайты Rokan ({ $sites }) и сертификаты ({ $certs }) останутся на хосте и продолжат работать. Для управления ими снова установите агент.
        [many] Сайты Rokan ({ $sites }) и сертификаты ({ $certs }) останутся на хосте и продолжат работать. Для управления ими снова установите агент.
       *[other] Сайты Rokan ({ $sites }) и сертификаты ({ $certs }) останутся на хосте и продолжат работать. Для управления ими снова установите агент.
    }
agent-uninstall-retained = Сайты и сертификаты Rokan останутся на хосте и продолжат работать. Для управления ими снова установите агент.
ui-sites = Сайты
ui-site-tab-sites = Сайты
ui-site-tab-stats = Статистика
ui-stats-today = Сегодня
ui-stats-yesterday = Вчера
ui-stats-last7 = За 7 дней
ui-stats-last30 = За 30 дней
ui-stats-all-sites = Все сайты
ui-stats-pv = Просмотры
ui-stats-uv = Посетители
ui-stats-ips = IP-адреса
ui-stats-bytes = Трафик
ui-stats-requests = Запросы
ui-stats-error-rate = Доля ошибок
ui-stats-paths = Популярные пути
ui-stats-referrers = Источники
ui-stats-visitor-ips = IP посетителей
ui-stats-countries = Регионы
ui-stats-country-unknown = Неизвестно
ui-stats-geo-credit = Геоданные IP от DB-IP
ui-stats-geo-pending = База IP ещё не загружена. Регионы пока помечены как неизвестные.
ui-stats-geo-failed = Не удалось загрузить базу IP. Агент повторит попытку завтра.
ui-stats-clients = Клиенты и роботы
ui-stats-statuses = Коды ответа
ui-stats-errors = Запросы с ошибками
ui-stats-slow = Медленные запросы
ui-stats-direct = Прямой переход
ui-stats-other = Другое
ui-stats-settings = Настройки статистики…
ui-stats-retention = Дней хранения
ui-stats-view = Показать статистику
ui-site-stats-toggle = Статистика посещений
ui-site-stats-toggle-note = При отключении учёт посещений прекратится. Собранные данные останутся до конца срока хранения.
ui-stats-empty = За выбранный период посещений нет.
ui-stats-disabled = Статистика посещений сайта отключена.
ui-stats-manual = Сайт создан вне Rokan и не включён в статистику.
ui-stats-dropped =
    { $count ->
        [one] Исключено слишком длинных записей — { $count }.
        [few] Исключено слишком длинных записей — { $count }.
        [many] Исключено слишком длинных записей — { $count }.
       *[other] Исключено слишком длинных записей — { $count }.
    }
ui-stats-unavailable = Статистика недоступна
ui-stats-host = Время хоста
ui-stats-hourly = По часам
ui-stats-daily = По дням
ui-stats-dates = С { $from } по { $to }
ui-stats-recent = Последние 200 запросов (хранится 500 на сайт)
ui-stats-retention-note = Укажите от 1 до 365 дней. Старые данные удаляются ежедневно.
ui-stats-empty-note = Посещения учитываются с момента включения статистики. Агент сохраняет данные каждую минуту.
ui-stats-disabled-note = Ниже приведены данные до отключения учёта.
ui-stats-manual-note = Учитываются только сайты, созданные и управляемые в Rokan.
ui-stats-no-sites = На хосте нет сайтов Rokan
ui-stats-no-sites-note = На новых сайтах статистика включена по умолчанию.
ui-stats-client = Клиенты
ui-stats-spider = Роботы
ui-stats-share = Доля
ui-stats-count = Число
ui-stats-average = Среднее
ui-stats-method = Метод
ui-stats-no-rows = Нет записей
ui-stats-duration =
    { $time ->
        [one] { $time } мс
        [few] { $time } мс
        [many] { $time } мс
       *[other] { $time } мс
    }

ui-site-default = Сайт по умолчанию (_)
ui-site-directory = Каталог сайта { $path }
ui-site-stopped = Не запущен
ui-site-main = Изменить основную конфигурацию (nginx.conf)…
ui-site-main-short = Изменить основную конфигурацию…
ui-site-service = Показать nginx в службах
ui-site-type = Тип
ui-site-target = Целевой URL
ui-site-target-column = Назначение
ui-site-listen = Прослушивание
ui-site-config = Файл конфигурации
ui-site-log = Журнал доступа
ui-site-log-unlisted = Этого журнала доступа нет в списке хоста.
ui-site-modified = Изменено
ui-site-line =
    { $line ->
        [one] Строка { $line }
        [few] Строка { $line }
        [many] Строка { $line }
       *[other] Строка { $line }
    }
ui-site-others = Другие сайты в файле
ui-site-manual-note = Сайт создан вне Rokan. Измените конфигурацию вручную в виде текста.
ui-site-forward = Проксирование
ui-site-forward-target = Адрес назначения
ui-site-cert-path = Файл сертификата
ui-site-on = Вкл.
ui-site-off = Выкл.
ui-site-disable = Выкл…
ui-site-enable = Вкл.
manage-site-restore-files =
    { $count ->
        [one] Не удалось восстановить конфигурацию nginx. Файлов не восстановлено — { $count }.
        [few] Не удалось восстановить конфигурацию nginx. Файлов не восстановлено — { $count }.
        [many] Не удалось восстановить конфигурацию nginx. Файлов не восстановлено — { $count }.
       *[other] Не удалось восстановить конфигурацию nginx. Файлов не восстановлено — { $count }.
    }
ui-site-read-note = Список может быть неполным. Конфликты доменов проверены только в прочитанной части конфигурации.
ui-site-check-files = Проверьте файлы и повторите попытку.
ui-site-applied = Изменения сайта { $name } применены. nginx перечитал конфигурацию.
ui-site-logs-help = Проверьте журнал ошибок nginx в разделе «Журналы».
ui-site-timeout = Истекло время ожидания перечитывания конфигурации nginx или открытия портов { $ports }. Изменения отменены.
ui-site-used = Домен занят
ui-site-busy = Порт занят
ui-site-worker = В основной конфигурации нет директивы user
ui-site-preserved = Правки сохранены.
ui-site-view-history = Просмотреть…
ui-site-version-create = Создание
ui-site-version-edit = Изменение
ui-site-version-enable = Включение
ui-site-version-disable = Отключение
ui-site-version-restore = Восстановление
ui-site-version-overwrite = Перезапись
ui-site-port-name =
    { $port ->
        [one] { $name } (порт { $port })
        [few] { $name } (порт { $port })
        [many] { $name } (порт { $port })
       *[other] { $name } (порт { $port })
    }
ui-site-expires =
    { $days ->
        [one] { $days } дн.
        [few] { $days } дн.
        [many] { $days } дн.
       *[other] { $days } дн.
    }
ui-site-history = История версий
ui-site-history-note = Хранятся последние 5 версий. При восстановлении конфигурация создаётся заново из выбранной версии. Пароли доступа не меняются.
ui-site-current = Текущая
ui-site-restore-this = Восстановить эту версию…
ui-site-restore-title = Восстановить версию от { $time }?
ui-site-restore-detail = Конфигурация будет создана заново, nginx перечитает её. Текущие настройки сохранятся в истории. Пароли доступа останутся прежними.
ui-site-restore = Восстановить
ui-site-edit-config = Изменить конфигурацию
ui-site-impact =
    { $count ->
        [one] Сохранение затронет все сайты файла ({ $count }) — { $sites }.
        [few] Сохранение затронет все сайты файла ({ $count }) — { $sites }.
        [many] Сохранение затронет все сайты файла ({ $count }) — { $sites }.
       *[other] Сохранение затронет все сайты файла ({ $count }) — { $sites }.
    }
ui-site-file-restore = Будет создана копия текущего файла. При восстановлении конфигурация пройдёт проверку, затем nginx перечитает её.
ui-site-file-invalid = Нельзя изменить { $path }. Нужен текст UTF-8 до 256 КиБ.
ui-site-conflict = Конфигурация изменена извне. Локальный черновик сохранён. При повторной загрузке локальные правки будут потеряны.
ui-site-disable-title = Отключить сайт { $name }?
ui-site-disable-detail = Файл конфигурации будет удалён, nginx перечитает настройки. Параметры сохранятся для повторного включения. На запросы к этим доменам ответит сайт хоста по умолчанию.
ui-site-delete-title = Удалить сайт { $name }?
ui-site-delete-detail = Файл конфигурации, настройки и история будут удалены, затем nginx перечитает конфигурацию. Отменить действие нельзя.
ui-site-delete-root = Также удалить каталог сайта { $path }
ui-site-edited-title = Конфигурация { $name } изменена вручную
ui-site-edited-detail = { $file } отличается от последней конфигурации Rokan. Перезапишите файл по форме или перейдите к ручной настройке для правки текста.
ui-site-missing-title = Конфигурация { $name } удалена
ui-site-missing-detail = Настройки сайта сохранились. Для восстановления создайте конфигурацию заново и перечитайте её в nginx.
ui-site-regenerate = Создать заново
ui-site-save = Сохранить и применить
ui-site-save-note = Проверка конфигурации и её перечитывание в nginx. При ошибке изменения отменяются.
ui-site-name-hint = Файл конфигурации rokan-{ $name }.conf. После создания имя изменить нельзя.
ui-site-locked = После создания изменить нельзя
ui-site-domains-hint = По одному в строке. Поддерживаются маски вида *.example.com.
ui-site-http = Порт HTTP
ui-site-http-hint = Пусто — отключить HTTP
ui-site-https = Включить HTTPS
ui-site-https-port = Порт HTTPS
ui-site-redirect-https = Перенаправлять HTTP на HTTPS
ui-site-hsts = HSTS обязывает браузеры использовать HTTPS для этих доменов в течение года. Последующее отключение HSTS или HTTPS не отменит это для прежних посетителей.
ui-site-select-cert = Выбрать сертификат
ui-site-uncovered = Сертификат не охватывает эти домены
ui-site-bind = Всё равно привязать
ui-site-proxy-example = Пример — { $source } передаётся на { $target }. Путь назначения заменяет совпавший префикс.
ui-site-remove-proxy =
    { $row ->
        [one] Убрать прокси (строка { $row })
        [few] Убрать прокси (строка { $row })
        [many] Убрать прокси (строка { $row })
       *[other] Убрать прокси (строка { $row })
    }
ui-site-root = Каталог сайта
ui-site-root-hint = Если стандартного каталога нет, он будет создан с владельцем { $user } и временной главной страницей. Остальные каталоги должны уже существовать.
ui-site-index = Индексные файлы
ui-site-index-hint = Разделяйте имена файлов пробелами
ui-site-method = Способ
ui-site-permanent = Постоянное (301)
ui-site-temporary = Временное (302)
ui-site-keep = Сохранять путь и запрос
ui-site-redirect-example = Пример — { $source } перенаправляется на { $target }.
ui-site-rules = Правила перенаправления
ui-site-remove-rule =
    { $row ->
        [one] Убрать правило (строка { $row })
        [few] Убрать правило (строка { $row })
        [many] Убрать правило (строка { $row })
       *[other] Убрать правило (строка { $row })
    }
ui-site-access = Контроль доступа
ui-site-password = Пароль доступа
ui-site-add-user = Добавить пользователя
ui-site-remove-user =
    { $row ->
        [one] Убрать пользователя (строка { $row })
        [few] Убрать пользователя (строка { $row })
        [many] Убрать пользователя (строка { $row })
       *[other] Убрать пользователя (строка { $row })
    }
ui-site-password-note = Действует на всём сайте. Сохранённые пароли нельзя просмотреть. Оставьте поле пустым для сохранения текущего пароля.
ui-site-plain = HTTPS отключён. Пароли доступа будут передаваться открытым текстом.
ui-site-unchanged = Без изменений
ui-site-limit = Лимит запросов
ui-site-rate = Запросов с IP в секунду
ui-site-burst = Всплеск
ui-site-burst-note = Кратковременный запас запросов
ui-site-custom = Своя конфигурация
ui-site-custom-note = Вставляется без изменений в конец блока server. До 16 КиБ.
ui-site-absent = На хосте не установлен nginx
ui-site-package = Добавить официальный репозиторий nginx.org, установить стабильную версию nginx и включить автозапуск.
ui-site-no-package = На хосте нет apt, dnf или pacman. Установите программу вручную и обновите страницу.
ui-site-installing = Установка nginx…
ui-site-install-note = Установка на хосте продолжится после ухода со страницы или отключения.
ui-site-slow = Установка продолжается уже 10 минут…
ui-site-slow-note = Возможно, менеджер пакетов ждёт завершения другой установки.
ui-site-installed = nginx установлен и запущен.
ui-site-install-failed = Не удалось установить nginx.
ui-site-start-failed = nginx установлен, но запустить его не удалось.
ui-site-enable-failed = nginx установлен, но включить автозапуск не удалось.
ui-site-exit =
    { $code ->
        [one] Код выхода { $code }
        [few] Код выхода { $code }
        [many] Код выхода { $code }
       *[other] Код выхода { $code }
    }
ui-site-logs-note = Подробности в разделе «Журналы».
ui-site-read-only = Сайты доступны только для чтения.
ui-site-include = Для создания сайтов добавьте в блок http основной конфигурации директиву include /etc/nginx/conf.d/*.conf;
ui-site-repair = Исправьте ошибку через «Изменить конфигурацию» и повторите попытку.
ui-site-output = Показать вывод
ui-site-copy = Копировать вывод
ui-site-stopped-note = Изменения сохранятся и вступят в силу при следующем запуске.
ui-site-not-reloaded = nginx не перечитал конфигурацию.
ui-site-closed = Межсетевой экран блокирует порты { $ports }. Сайт { $name } недоступен извне.
ui-site-open = Разрешить
ui-site-allow = Разрешить
ui-site-selinux-note = Разрешение включает httpd_can_network_connect.
ui-site-not-included =
    { $count ->
        [one] Основная конфигурация больше не включает { $path }. Не загружено сайтов Rokan — { $count }.
        [few] Основная конфигурация больше не включает { $path }. Не загружено сайтов Rokan — { $count }.
        [many] Основная конфигурация больше не включает { $path }. Не загружено сайтов Rokan — { $count }.
       *[other] Основная конфигурация больше не включает { $path }. Не загружено сайтов Rokan — { $count }.
    }
ui-cert-not-due-detail =
    { $days ->
        [one] certbot продлевает сертификаты в последние 30 дней действия. Осталось { $days } дн.
        [few] certbot продлевает сертификаты в последние 30 дней действия. Осталось { $days } дн.
        [many] certbot продлевает сертификаты в последние 30 дней действия. Осталось { $days } дн.
       *[other] certbot продлевает сертификаты в последние 30 дней действия. Осталось { $days } дн.
    }
ui-cert-passed-detail = Проверка прошла в тестовой среде центра сертификации. Сертификат не изменён. Автопродление возможно.
ui-cert-chain-order =
    { $next ->
        [one] Сертификат { $next } не является издателем сертификата { $previous }.
        [few] Сертификат { $next } не является издателем сертификата { $previous }.
        [many] Сертификат { $next } не является издателем сертификата { $previous }.
       *[other] Сертификат { $next } не является издателем сертификата { $previous }.
    }
ui-cert-expired-on = Сертификат истёк { $date }.
ui-cert-valid-from = Сертификат действует с { $date }.
ui-cert-uncovered = Домены вне нового сертификата
ui-cert-uncovered-note = { $domains }. Сертификат по-прежнему используется на сайтах { $sites }. Браузеры покажут ошибку сертификата.
ui-cert-replace-failed = Конфигурация не прошла проверку. Используется прежний сертификат.
ui-issue-done-days =
    { $days ->
        [one] Сертификат выдан. Истекает через { $days } дн.
        [few] Сертификат выдан. Истекает через { $days } дн.
        [many] Сертификат выдан. Истекает через { $days } дн.
       *[other] Сертификат выдан. Истекает через { $days } дн.
    }
ui-issue-cloud-saved = Это устройство продлевает сертификат при подключении к хосту. Выберите сертификат в настройках HTTPS сайта.
ui-issue-config = Конфигурация не прошла проверку.
ui-issue-no-order = Ошибка проверки пути. Заказ не создан и не учтён в лимите.
ui-issue-dns-timeout = Запрос отменён после 10 минут без подтверждения. Добавленные записи можно удалить.
ui-issue-cloud = DNS · Cloudflare ({ $name })
ui-issue-early-note =
    { $days ->
        [one] Сертификат истекает через { $days } дн. Автопродление начнётся, когда останется менее трети срока действия. Частые запросы могут превысить лимит центра сертификации.
        [few] Сертификат истекает через { $days } дн. Автопродление начнётся, когда останется менее трети срока действия. Частые запросы могут превысить лимит центра сертификации.
        [many] Сертификат истекает через { $days } дн. Автопродление начнётся, когда останется менее трети срока действия. Частые запросы могут превысить лимит центра сертификации.
       *[other] Сертификат истекает через { $days } дн. Автопродление начнётся, когда останется менее трети срока действия. Частые запросы могут превысить лимит центра сертификации.
    }
ui-issue-manual-early =
    { $days ->
        [one] Сертификат истекает через { $days } дн. Частые запросы могут превысить лимит центра сертификации.
        [few] Сертификат истекает через { $days } дн. Частые запросы могут превысить лимит центра сертификации.
        [many] Сертификат истекает через { $days } дн. Частые запросы могут превысить лимит центра сертификации.
       *[other] Сертификат истекает через { $days } дн. Частые запросы могут превысить лимит центра сертификации.
    }
ui-issue-renew-not-deployed = Новый сертификат выдан, но не установлен — { $reason }
ui-issue-renew-old = Сайт всё ещё использует старый сертификат.
ui-issue-site-failed = Сайт по-прежнему доступен только по HTTP.
ui-issue-site-edit = Изменить сайт…
ui-cert-chain = Цепочка сертификатов (PEM)
ui-cert-chain-note = Сначала укажите сертификат сайта, затем промежуточные сертификаты.
ui-cert-private = Закрытый ключ (PEM)
ui-cert-chain-hint = Вставьте цепочку сертификатов или выберите файл
ui-cert-private-hint = Вставьте закрытый ключ или выберите файл
ui-cert-private-note = Незашифрованный ключ RSA или ECDSA (P-256, P-384). Закрытый ключ хранится только на этом хосте. После загрузки просмотреть его нельзя.
ui-cert-replace-note =
    { $count ->
        [one] Сайтов с этим сертификатом — { $count }. После проверки nginx перечитает конфигурацию. При ошибке прежний сертификат сохранится на сайтах { $sites }
        [few] Сайтов с этим сертификатом — { $count }. После проверки nginx перечитает конфигурацию. При ошибке прежний сертификат сохранится на сайтах { $sites }
        [many] Сайтов с этим сертификатом — { $count }. После проверки nginx перечитает конфигурацию. При ошибке прежний сертификат сохранится на сайтах { $sites }
       *[other] Сайтов с этим сертификатом — { $count }. После проверки nginx перечитает конфигурацию. При ошибке прежний сертификат сохранится на сайтах { $sites }
    }
ui-cert-replace-anyway = Всё равно заменить
ui-cert-delete-title = Удалить сертификат { $name }?
ui-cert-delete-detail = Сертификат и его закрытый ключ будут безвозвратно удалены с хоста.
ui-cert-trust = Доверие
ui-cert-untrusted = Браузеры могут не доверять сертификату
ui-cert-replaced =
    { $days ->
        [one] Заменено. Новый сертификат истекает через { $days } дн.
        [few] Заменено. Новый сертификат истекает через { $days } дн.
        [many] Заменено. Новый сертификат истекает через { $days } дн.
       *[other] Заменено. Новый сертификат истекает через { $days } дн.
    }
ui-cert-unused = Ни один сайт не использует этот сертификат.

manage-site-root-mounted = Сайт удалён. Каталог сохранён из-за обнаруженной или возможной точки монтирования.
manage-site-root-referenced = Сайт удалён. Каталог сохранён, так как его может использовать другой сайт.
manage-site-command = Хост не смог выполнить команду управления сайтом.

ui-site-reread = Перечитать с хоста
ui-cert-reused = Выбран уже сохранённый сертификат. Исходная привязка не изменена.

monitor-agent-pending-sites = До замены или удаления агента откатите незавершённые изменения сайта.
monitor-agent-missing-flock = Для замены или удаления агента на хосте нужен flock. Сначала установите util-linux.

manage-issue-start = Запросить сертификат
manage-issue-renew = Продлить сертификат
manage-issue-deploy = Повторить установку сертификата
manage-issue-create = Создать записи DNS
manage-issue-remove = Удалить записи DNS
manage-issue-probe = Проверочный файл HTTP недоступен. Проверьте сайт и перенаправления.
manage-issue-wildcard = Для сертификатов с маской нужна проверка DNS.
manage-issue-limit = Достигнут лимит запросов центра сертификации. Повторите после указанного времени.
manage-issue-auth = Центр сертификации не смог подтвердить владение доменом.
manage-issue-dns-timeout = Время проверки DNS истекло.
manage-issue-ca-unreachable = Центр сертификации недоступен.
manage-issue-ca-response = Неверный ответ центра сертификации.
manage-issue-timeout = Время заказа сертификата истекло.
manage-issue-aborted = Запрос сертификата отменён.
manage-issue-restarted = При выдаче агент перезапустился.
manage-issue-storage = Не удалось прочитать или сохранить файлы сертификата на хосте.
manage-issue-deployment = Не удалось установить сертификат.
manage-issue-reload = nginx не смог перечитать сертификат. Повторите установку.
manage-issue-bind = Не удалось привязать сертификат к сайту.
manage-issue-token = Выбранный токен Cloudflare недоступен. Проверьте секрет платформы и имя переменной.
manage-issue-provider = Cloudflare не смог создать записи TXT. Проверьте зону и права токена.
manage-issue-mismatch = Имена записей DNS от агента не совпадают с запрошенными доменами. Запрос остановлен.
manage-issue-save = Не удалось сохранить локальные настройки продления через DNS. Перед продлением проверьте сертификат.

ui-issue-apply = Запросить
ui-issue-domains = По одному домену в строке. Для масок нужна проверка DNS.
ui-issue-invalid = Укажите до 100 разных доменов. Для интернационализированных доменов используйте Punycode.
ui-issue-validation = Способ проверки
ui-issue-http = Проверка файлом
ui-issue-dns = Проверка DNS
ui-issue-file-note = Сайт должен отвечать на проверку через порт 80. Агент продлит сертификат до истечения срока.
ui-issue-cloud-note = Это устройство добавляет записи Cloudflare и продлевает сертификат при подключении. Токен остаётся на устройстве.
ui-issue-manual-note = Добавьте записи TXT у провайдера DNS. До истечения срока продлите сертификат вручную.
ui-issue-platform = Провайдер DNS
ui-issue-manual = Добавить записи вручную
ui-issue-email = Контактная почта (необязательно)
ui-issue-email-note = Центр сертификации может присылать на этот адрес уведомления о сроке действия и учётной записи.
ui-issue-email-error = Введите корректный адрес электронной почты.
ui-issue-staging = Сначала проверить в тестовой среде
ui-issue-terms = Запрашивая сертификат, вы принимаете соглашение с подписчиком Let’s Encrypt.
ui-issue-probe = Проверить пути подтверждения
ui-issue-account = Подготовить учётную запись
ui-issue-order = Создать заказ
ui-issue-validate = Ожидание проверки доменов центром сертификации
ui-issue-finalize = Выпустить сертификат
ui-issue-download = Скачать сертификат
ui-issue-deploy = Установить в nginx
ui-issue-waiting = Ожидание записей DNS
ui-issue-remaining =
    { $minutes ->
        [one] Осталось { $minutes } мин { $seconds } с. По истечении времени запрос завершится ошибкой.
        [few] Осталось { $minutes } мин { $seconds } с. По истечении времени запрос завершится ошибкой.
        [many] Осталось { $minutes } мин { $seconds } с. По истечении времени запрос завершится ошибкой.
       *[other] Осталось { $minutes } мин { $seconds } с. По истечении времени запрос завершится ошибкой.
    }
ui-issue-records =
    { $count ->
        [one] Добавьте у провайдера DNS следующие записи TXT ({ $count }). Сохраните все записи с одинаковым именем.
        [few] Добавьте у провайдера DNS следующие записи TXT ({ $count }). Сохраните все записи с одинаковым именем.
        [many] Добавьте у провайдера DNS следующие записи TXT ({ $count }). Сохраните все записи с одинаковым именем.
       *[other] Добавьте у провайдера DNS следующие записи TXT ({ $count }). Сохраните все записи с одинаковым именем.
    }
ui-issue-name-value = Имя / значение
ui-issue-copy =
    { $index ->
        [one] Копировать значение TXT для { $name }, запись № { $index }
        [few] Копировать значение TXT для { $name }, запись № { $index }
        [many] Копировать значение TXT для { $name }, запись № { $index }
       *[other] Копировать значение TXT для { $name }, запись № { $index }
    }
ui-issue-cancel = Отменить запрос
ui-issue-continue = Записи добавлены, продолжить
ui-issue-pending = Спустя 5 минут часть записей TXT ещё не видна. Распространение изменений DNS может занять время.
ui-issue-force = Всё равно продолжить
ui-issue-wait = Продолжить ожидание
ui-issue-checking = Ожидание распространения изменений DNS…
ui-issue-created =
    { $count ->
        [one] Добавить записи TXT через Cloudflare ({ $count })
        [few] Добавить записи TXT через Cloudflare ({ $count })
        [many] Добавить записи TXT через Cloudflare ({ $count })
       *[other] Добавить записи TXT через Cloudflare ({ $count })
    }
ui-issue-done = Сертификат выдан.
ui-issue-saved = Агент автоматически продлит сертификат, когда останется менее трети срока действия. Выберите сертификат в настройках HTTPS сайта.
ui-issue-cleanup = Эти записи TXT больше не нужны, их можно удалить
ui-issue-test-done = Тестовый запрос выполнен.
ui-issue-test-note = Проверка и выдача прошли успешно. Браузеры не доверяют тестовым сертификатам. Сертификат не сохранён.
ui-issue-production = Запросить в рабочей среде
ui-issue-undeployed = Сертификат выдан и сохранён, но не установлен — { $reason }
ui-issue-no-output = Для этой установки нет вывода nginx.
ui-issue-undeployed-note = Сайт использует прежний сертификат. Исправьте конфигурацию и повторите установку без нового запроса.
ui-issue-deploy-retry = Повторить установку
ui-issue-retry = Запросить снова
ui-issue-probe-error = Путь проверки { $domain } вернул { $status }.
ui-issue-probe-missing = Создайте сайт для домена или добавьте домен к существующему сайту.
ui-issue-probe-note = Убедитесь, что сайт слушает порт 80 и не перенаправляет /.well-known/acme-challenge/ на другой адрес.
ui-issue-auth-note = Проверьте DNS, настройки CDN и доступ к порту 80 через межсетевой экран. Локальная проверка не подтверждает доступ извне.
ui-issue-limit = Центр сертификации ограничил запросы для этого домена. Повторите после { $time }.
ui-issue-origin = Rokan · Выдан
ui-issue-auto = Включено · Агент проверяет ежедневно
ui-issue-cloud-auto = Вкл. · Это устройство продлевает при подключении к хосту
ui-issue-manual-auto = Выкл. · Нужно ручное продление
ui-issue-manual-dns = DNS · Вручную
ui-issue-last = Последнее продление
ui-issue-next = Следующая попытка
ui-issue-ok = Успешно
ui-issue-failed = Ошибка последнего продления — { $reason }
ui-issue-previous = Сайт продолжает использовать текущий сертификат.
ui-issue-early = Продлить { $name } сейчас?
ui-issue-replace = Замена отключит автопродление
ui-issue-replace-note = { $name } выдан через Rokan. При замене источник сменится на «Загружен», автопродление отключится.
ui-issue-replace-go = Продолжить замену
ui-issue-port = Для проверки файлом нужен порт HTTP 80.
ui-issue-site-save = Сохранить и запросить сертификат
ui-issue-site-note = Запросить после сохранения с проверкой файлом
ui-issue-site-http = Сохранить сайт только с HTTP
ui-issue-site-bind = Привязать сертификат и включить HTTPS
ui-issue-site-conflict = Во время выдачи сайт изменился. Сертификат сохранён без автоматической привязки. Выберите его в настройках сайта.
ui-issue-site-incomplete = Запрос сертификата не завершён. Сайт доступен только по HTTP.
ui-issue-resume = Продолжить запрос
ui-issue-progress = Показать ход выполнения
ui-issue-remote = Запросом управляет другой сеанс. Доступен только просмотр хода выполнения.
ui-issue-running = В работе
ui-issue-next-step = Не начато
ui-issue-redirected = Теперь запросы HTTP перенаправляются на HTTPS.
ui-issue-manual-renew = Продлите вручную до истечения срока. Для продления добавьте новые записи у провайдера DNS.
ui-issue-probe-unreachable = На порту 80 нет сайта для { $domain } или недоступен файл проверки. Заказ не создан.
ui-issue-auth-dns = Проверьте имена и значения записей DNS. Сохраните все одноимённые записи TXT.
ui-issue-probed = Файл проверки для { $domains } доступен на порту 80.
ui-issue-http-ready = { $name } обслуживает HTTP на порту 80.
ui-issue-next-note = Следующая автоматическая попытка — { $time }.
ui-issue-copy-name =
    { $index ->
        [one] Копировать имя записи TXT № { $index }
        [few] Копировать имя записи TXT № { $index }
        [many] Копировать имя записи TXT № { $index }
       *[other] Копировать имя записи TXT № { $index }
    }
manage-issue-download = Сертификат выдан, но цепочка не сохранена. Получите её из исходного заказа.
ui-issue-fetch = Получить и установить
ui-issue-plain = До привязки сертификата пароли доступа будут передаваться по HTTP открытым текстом.
ui-issue-unsaved = Автопродление не настроено. Не удалось сохранить локальные настройки продления через DNS.
ui-issue-save-retry = Повторить сохранение настроек
ui-issue-kept = Сертификат сохранён. Сайт пока работает только по HTTP. Выберите сертификат в настройках сайта.
ui-issue-cancel-bind = Не удалось отменить автопривязку. Проверьте состояние HTTPS на сайте.

manage-security-install = Установить fail2ban
manage-security-ban = Заблокировать адрес
manage-security-unban = Разблокировать адрес
manage-security-jail = Изменить правило блокировки
manage-security-allow = Обновить список разрешений
manage-ssh-settings = Обновить настройки SSH
manage-ssh-restore = Не удалось восстановить настройки SSH. Сохраните подключение и проверьте конфигурацию SSH.
manage-ssh-failed = Не удалось применить настройки SSH.
manage-ssh-save-failed = SSH обновлён, но новый порт не сохранён локально. Оставьте прежний порт открытым.
manage-ssh-overridden = Другие файлы переопределяют настройки SSH. Изменения отменены.
manage-ssh-password = Здесь используется пароль или интерактивный ввод. Прежде чем отключить вход по паролю, подключитесь к хосту по ключу.
manage-ssh-pubkey = Подключение использует открытый ключ. Оставьте вход по открытому ключу включённым.
manage-ssh-root = Вы подключены как root. Отключить вход root нельзя.
manage-ban-current = Адрес текущего подключения нельзя заблокировать.
manage-ban-allowed = Адрес в списке разрешений.
manage-origin-unsupported = nginx на хосте собран без модуля realip и не может определить реальный адрес посетителя.
manage-origin-range = Неверный диапазон доверенных прокси { $value }.
manage-ban-positive = Число попыток, интервал наблюдения и срок блокировки должны быть больше нуля.
manage-ban-limit = Сначала включите ограничение частоты запросов, затем блокировки.
manage-ban-pending = Правила блокировки не обновлены. Повторите синхронизацию.
manage-firewall-policy = Изменить политику по умолчанию
manage-firewall-forward-add = Добавить проброс портов
manage-firewall-forward-delete = Убрать проброс портов
manage-firewall-ping = Изменить политику ping
manage-firewall-in = Входящие
manage-firewall-out = Исходящие
manage-firewall-destination = Назначение { $source }

ui-sec-title = Безопасность
ui-sec-ssh = Действующие настройки (sshd -T)
ui-sec-logs = История входов
ui-sec-edit = Изменить…
ui-sec-password = Вход по паролю
ui-sec-key = Вход по открытому ключу
ui-sec-root = Вход root
ui-sec-keys = Только ключи
ui-sec-deny = Запретить
ui-sec-socket = На этом хосте подключения принимает ssh.socket.
ui-sec-socket-detail = При изменении портов обновятся и перезапустятся ssh.socket и ssh.service. Текущие подключения сохранятся.
ui-sec-matches = Блоки Match в sshd_config переопределяют эти значения для отдельных пользователей или источников.
ui-sec-no-ssh = Настройки SSH недоступны.
ui-sec-kbd = Также управляет интерактивным входом
ui-sec-kbd-method = Интерактивный ввод
ui-sec-port-note = Разделяйте порты запятыми. Оба останутся открытыми до проверки нового и закрытия старого.
ui-sec-port-error = Укажите порты от 1 до 65535. Оставьте текущий порт или добавьте новый.
ui-sec-apply = Применить
ui-sec-done = Настройки SSH применены.
ui-sec-keep = Пока оставьте оба порта открытыми.
ui-sec-switch =
    { $port ->
        [one] Порт { $port } проверен и сохранён. Перед закрытием старого порта подключитесь к хосту заново.
        [few] Порт { $port } проверен и сохранён. Перед закрытием старого порта подключитесь к хосту заново.
        [many] Порт { $port } проверен и сохранён. Перед закрытием старого порта подключитесь к хосту заново.
       *[other] Порт { $port } проверен и сохранён. Перед закрытием старого порта подключитесь к хосту заново.
    }
ui-sec-ready =
    { $port ->
        [one] Подключено через порт { $port }.
        [few] Подключено через порт { $port }.
        [many] Подключено через порт { $port }.
       *[other] Подключено через порт { $port }.
    }
ui-sec-old =
    { $port ->
        [one] Порт { $port } всё ещё прослушивается.
        [few] Порт { $port } всё ещё прослушивается.
        [many] Порт { $port } всё ещё прослушивается.
       *[other] Порт { $port } всё ещё прослушивается.
    }
ui-sec-close-old =
    { $port ->
        [one] Закрыть старый порт { $port }
        [few] Закрыть старый порт { $port }
        [many] Закрыть старый порт { $port }
       *[other] Закрыть старый порт { $port }
    }
ui-sec-remove-rule =
    { $port ->
        [one] Также удалить правила, разрешающие порт { $port }
        [few] Также удалить правила, разрешающие порт { $port }
        [many] Также удалить правила, разрешающие порт { $port }
       *[other] Также удалить правила, разрешающие порт { $port }
    }
ui-sec-later = Позже
ui-sec-failed =
    { $port ->
        [one] Не удалось подключиться к порту { $port }. Изменения отменены.
        [few] Не удалось подключиться к порту { $port }. Изменения отменены.
        [many] Не удалось подключиться к порту { $port }. Изменения отменены.
       *[other] Не удалось подключиться к порту { $port }. Изменения отменены.
    }
ui-sec-check =
    { $port ->
        [one] sshd по-прежнему слушает порт { $old }. Проверьте, разрешён ли порт { $port } в облачной группе безопасности или вышестоящем межсетевом экране.
        [few] sshd по-прежнему слушает порт { $old }. Проверьте, разрешён ли порт { $port } в облачной группе безопасности или вышестоящем межсетевом экране.
        [many] sshd по-прежнему слушает порт { $old }. Проверьте, разрешён ли порт { $port } в облачной группе безопасности или вышестоящем межсетевом экране.
       *[other] sshd по-прежнему слушает порт { $old }. Проверьте, разрешён ли порт { $port } в облачной группе безопасности или вышестоящем межсетевом экране.
    }
ui-sec-overridden = Эти файлы читаются раньше настроек Rokan. sshd использует первое прочитанное значение.
ui-sec-time =
    { $n ->
        [one] Осталось { $n } с
        [few] Осталось { $n } с
        [many] Осталось { $n } с
       *[other] Осталось { $n } с
    }
ui-sec-missing = На хосте не установлен fail2ban
ui-sec-install-note = fail2ban автоматически блокирует адреса по журналам, например при ошибках входа. По умолчанию 5 неудачных входов SSH за 10 минут приводят к блокировке на час.
ui-sec-epel-note = В этой системе fail2ban доступен через EPEL. Сначала будет установлен epel-release для включения EPEL.
ui-sec-rhel = В этой системе fail2ban доступен через EPEL. Включите EPEL по инструкции Red Hat и обновите страницу.
ui-sec-epel = Включить EPEL и установить…
ui-sec-confirm-epel = Включить EPEL и установить fail2ban?
ui-sec-repo = Пакет epel-release добавит репозиторий EPEL, который поддерживает Fedora. Затем установится fail2ban.
ui-sec-enable = Включить и установить
ui-sec-old-version = Для управления правилами и блокировками обновите до версии 0.11 или новее.
ui-sec-installing = Установка fail2ban…
ui-sec-installed = fail2ban установлен и запущен.
ui-sec-install-failed = Не удалось установить fail2ban.
ui-sec-start-failed = fail2ban установлен, но запустить его не удалось.
ui-sec-enable-failed = fail2ban установлен, но включить автозапуск не удалось.
ui-sec-running = Работает
ui-sec-stopped = Остановлен
ui-sec-count =
    { $n ->
        [one] Заблокировано адресов { $n }
        [few] Заблокировано адресов { $n }
        [many] Заблокировано адресов { $n }
       *[other] Заблокировано адресов { $n }
    }
ui-sec-rules = Правила
ui-sec-name = Имя
ui-sec-attempts = Попытки
ui-sec-window = Интервал
ui-sec-duration = Срок бана
ui-sec-active = Баны
ui-sec-enabled = Включение
ui-sec-repeat = Повторные нарушения
ui-sec-manual = Ручная блокировка
ui-sec-other = Другое
ui-sec-site = Сайт { $name }
ui-sec-rule-edit = Изменить правило
ui-sec-rule-note = Блокировать адрес источника при достижении порога за заданный интервал.
ui-sec-bans = Блокировки
ui-sec-search = Поиск адресов
ui-sec-address = Адрес
ui-sec-at = Время блокировки
ui-sec-left = Осталось
ui-sec-permanent = Бессрочно
ui-sec-nginx = На сайте (403)
ui-sec-unban = Разбан
ui-sec-ban = Заблокировать
ui-sec-add-ban = Заблокировать вручную…
ui-sec-ban-hint = Для бессрочной блокировки добавьте запрещающее правило межсетевого экрана.
ui-sec-partial =
    { $n ->
        [one] Список сокращён. Всего записей — { $n }.
        [few] Список сокращён. Всего записей — { $n }.
        [many] Список сокращён. Всего записей — { $n }.
       *[other] Список сокращён. Всего записей — { $n }.
    }
ui-sec-allow = Список разрешений
ui-sec-all = Для всех правил
ui-sec-add = Добавить…
ui-sec-range = Адрес или сеть
ui-sec-added = Текущий адрес { $address } добавлен в список разрешений.
ui-sec-nat = Ошибки входа с этого адреса не вызовут блокировку. Через NAT или общий шлюз этот адрес могут использовать и другие люди.
ui-sec-undo = Отменить
ui-sec-remove = Убрать { $address } из списка разрешений?
ui-sec-remove-note = Этот адрес использует текущее подключение. После удаления повторные ошибки входа могут привести к блокировке.
ui-sec-note = Блокировки используют наборы адресов и не видны в правилах межсетевого экрана.
ui-sec-logins = Входы SSH · За 7 дней
ui-sec-journal = Читается из журналов хоста без сохранения
ui-sec-truncated =
    { $n ->
        [one] Учтены только последние записи ({ $n }). Более ранние не читались.
        [few] Учтены только последние записи ({ $n }). Более ранние не читались.
        [many] Учтены только последние записи ({ $n }). Более ранние не читались.
       *[other] Учтены только последние записи ({ $n }). Более ранние не читались.
    }
ui-sec-loading = Чтение журнала входов SSH…
ui-sec-empty = За 7 дней нет входов SSH. Возможно, хост хранит журналы меньше этого срока.
ui-sec-ok =
    { $n ->
        [one] Успешно { $n }
        [few] Успешно { $n }
        [many] Успешно { $n }
       *[other] Успешно { $n }
    }
ui-sec-fail =
    { $n ->
        [one] Ошибок { $n }
        [few] Ошибок { $n }
        [many] Ошибок { $n }
       *[other] Ошибок { $n }
    }
ui-sec-attackers = Больше всего ошибок входа
ui-sec-last =
    { $n ->
        [one] Ошибок { $n } · Последняя { $time }
        [few] Ошибок { $n } · Последняя { $time }
        [many] Ошибок { $n } · Последняя { $time }
       *[other] Ошибок { $n } · Последняя { $time }
    }
ui-sec-banned = Заблокирован
ui-sec-recent = Последние успешные входы
ui-sec-in = Вход
ui-sec-out = Выход
ui-sec-direction = Напр.
ui-sec-target = Назначение
ui-sec-unsupported = Эта версия firewalld не поддерживает исходящие правила.
ui-sec-forward = Проброс портов
ui-sec-add-forward = Добавить проброс
ui-sec-external = Внешний порт
ui-sec-dest = Адрес назначения
ui-sec-port = Целевой порт
ui-sec-local = Локально
ui-sec-loopback = Для локального проброса оставьте адрес назначения пустым.
ui-sec-docker = На хосте работает Docker. Его правила преобразования адресов могут конфликтовать с этими правилами.
ui-sec-masq = При пробросе на другие хосты для обратного трафика используется преобразование адресов на этом хосте.
ui-sec-policy = Политика по умолчанию
manage-firewall-default = По умолчанию
ui-sec-zone = Цель зоны по умолчанию { $zone }
ui-sec-reload = При перечитывании настроек firewalld временные правила будут потеряны.
ui-sec-dns = При запрете исходящего трафика разрешите исходящие подключения к DNS, репозиториям пакетов и другим нужным службам.
ui-sec-ping = Блокировать ping
ui-sec-unping = Разрешить ping
ui-sec-ping-note = Хост перестанет отвечать на эхо-запросы ICMP. Некоторые системы мониторинга проверяют доступность через ping.
ui-sec-inversion = Сначала отключите инверсию блокировки ICMP в этой зоне.
ui-sec-service = Показать { $name } в службах
ui-sec-origin = Источник
ui-sec-proxy = Сайт за CDN или прокси
ui-sec-real = Использовать реальные адреса посетителей для журналов, лимитов и блокировок.
ui-sec-provider = Прокси
ui-sec-custom = Своё расписание
ui-sec-cloud = Диапазоны адресов Cloudflare обновляются вместе с Rokan.
ui-sec-ranges = Адреса прокси
ui-sec-ranges-note = По одному адресу или сети в строке. Использовать X-Forwarded-For только для запросов от этих прокси.
ui-sec-limit = Бан за повторное превышение
ui-sec-need = Сначала установите fail2ban в разделе «Безопасность».
ui-sec-web = Блокировать источник на портах 80 и 443 в межсетевом экране.
ui-sec-web-proxy = nginx возвращает заблокированным посетителям код 403.
ui-sec-not-running = Сначала запустите fail2ban в разделе «Службы».
ui-sec-ssh-changes = Изменения могут затронуть другие учётные записи и способы входа.
ui-sec-firewall-target = Источник / назначение
ui-sec-close-error = Новый порт остаётся открытым. Перед повтором проверьте настройки SSH.
manage-fw-save-runtime = Текущие правила отличаются от постоянных. Сохраните текущие правила в постоянной конфигурации и повторите попытку.
manage-fw-policy-lockout =
    { $port ->
        [one] Эта входящая политика может закрыть новые подключения SSH на порту { $port }. При ошибке проверки политика восстановится в течение 60 секунд.
        [few] Эта входящая политика может закрыть новые подключения SSH на порту { $port }. При ошибке проверки политика восстановится в течение 60 секунд.
        [many] Эта входящая политика может закрыть новые подключения SSH на порту { $port }. При ошибке проверки политика восстановится в течение 60 секунд.
       *[other] Эта входящая политика может закрыть новые подключения SSH на порту { $port }. При ошибке проверки политика восстановится в течение 60 секунд.
    }
manage-security-restore = Не удалось восстановить fail2ban. Проверьте конфигурацию и активные jail.
manage-security-failed = Ошибка операции fail2ban.
manage-security-conflict = Настройки безопасности изменились. Обновите страницу.
manage-ban-rejected = Сайт сохранён, но правила блокировки не обновлены. Конфигурация fail2ban не прошла проверку.
ui-sec-block-ping = Блокировать ping?
ui-sec-ban-duration = Длительность
ui-sec-zone-accept = Принять
ui-sec-zone-reject = Отклонить
ui-sec-direct = Напрямую
ui-sec-output = Показать детали
ui-sec-mail = Блокировать исходящую почту
manage-override-password = Настройки восстановлены. Другая конфигурация переопределяет вход по паролю.
manage-override-key = Настройки восстановлены. Другая конфигурация переопределяет вход по открытому ключу.
manage-override-root = Настройки восстановлены. Другая конфигурация переопределяет вход root.
manage-override-port = Настройки восстановлены. Другая конфигурация переопределяет порт прослушивания.
ui-sec-limit-summary =
    { $rate ->
        [one] { $rate } в секунду, всплеск { $burst }
        [few] { $rate } в секунду, всплеск { $burst }
        [many] { $rate } в секунду, всплеск { $burst }
       *[other] { $rate } в секунду, всплеск { $burst }
    }
ui-sec-ban-summary =
    { $count ->
        [one] Попыток за { $seconds } с — { $count }, блокировка на { $duration }
        [few] Попыток за { $seconds } с — { $count }, блокировка на { $duration }
        [many] Попыток за { $seconds } с — { $count }, блокировка на { $duration }
       *[other] Попыток за { $seconds } с — { $count }, блокировка на { $duration }
    }
manage-ban-restore = Не удалось синхронизировать правила блокировки и восстановить прежнюю конфигурацию fail2ban. Проверьте настройки и активные jail.

manage-install-failed-stale = Нужный пакет не найден. Возможно, индекс репозитория устарел.
manage-install-failed-locked = Уже работает другой менеджер пакетов. Повторите позже.
manage-install-failed-signature = Подпись пакета не прошла проверку. Проверьте настройки репозиториев хоста.
manage-install-failed-untrusted-key = Ключ подписи nginx.org не совпал ни с одним отпечатком в Rokan. Установка остановлена без записи файлов репозитория.
manage-install-failed-other = Ошибка установки. Подробности в выводе.
manage-install-note-repo-unsupported = nginx.org не поддерживает эту версию ОС. Выбран системный репозиторий.
manage-install-note-repo-unreachable = nginx.org недоступен. Выбран системный репозиторий.
manage-install-note-include = В nginx.conf включён каталог сайтов Rokan. Копия исходного файла сохранена в { $path }.
manage-include-done = Каталог сайтов Rokan включён. Копия исходного файла сохранена в { $path }.
manage-include = Включить каталог сайтов Rokan
manage-package-install = Установить пакет
manage-package-update = Обновить пакет
manage-package-check = Проверить обновления
ui-package-upgrade-and-install = Обновить систему и установить…
ui-upgrade-confirm-title = Обновить всю систему?
ui-upgrade-confirm-body = pacman -Syu обновит все пакеты хоста, возможно, включая ядро. Может потребоваться перезагрузка. Отменить действие нельзя.
ui-upgrade-confirm-action = Обновить и установить
ui-upgrade-confirm-update = Обновить систему
ui-include-confirm-title = Включить каталог сайтов Rokan
ui-include-confirm-body = В конец блока http в { $path } нужно добавить строку ниже. Сначала будет создана копия файла. Изменения применятся только после успешной проверки nginx -t, иначе файл восстановится автоматически.
ui-include-confirm-action = Изменить nginx.conf
ui-include-manual = Rokan не может автоматически изменить конфигурацию nginx ({ $reason }). Вручную добавьте следующую строку в блок http и обновите страницу.
ui-include-no-http = блок http находится вне nginx.conf
ui-include-other-main = основной файл отличается от /etc/nginx/nginx.conf
ui-firewall-absent = На хосте нет ни ufw, ни firewalld
ui-firewall-install = Установить { $name }
ui-firewall-installed-inactive = Установлено, но не включено.
ui-package-source-official = Источник — nginx.org
ui-package-source-system = Источник — системный репозиторий
ui-package-official-note = Автоматические обновления безопасности не охватывают репозиторий nginx.org. Регулярно проверяйте обновления.
ui-package-check = Проверить обновления
ui-package-checking = Проверка…
ui-package-latest = Установлена последняя версия
ui-package-available = Доступна версия { $version }
ui-package-update = Обновить
ui-package-upgrade-system = Обновить систему…
ui-package-checked-at = Последняя проверка — { $time }
ui-site-package-arch = pacman установит nginx из официального репозитория Arch и включит автозапуск. Другие программы не обновятся.
ui-fw-cloud-note = Облачные группы безопасности всё ещё могут ограничивать доступ.
ui-fw-install-note =
    { $port ->
        [one] При включении межсетевого экрана сначала разрешается текущий порт SSH { $port }, затем проверяется новое подключение.
        [few] При включении межсетевого экрана сначала разрешается текущий порт SSH { $port }, затем проверяется новое подключение.
        [many] При включении межсетевого экрана сначала разрешается текущий порт SSH { $port }, затем проверяется новое подключение.
       *[other] При включении межсетевого экрана сначала разрешается текущий порт SSH { $port }, затем проверяется новое подключение.
    }
ui-fw-installing = Установка { $name }…
ui-package-install-error = Ошибка установки — { $reason }
ui-package-check-error = Не удалось проверить обновления.
ui-package-update-error = Ошибка обновления.
ui-package-stale-note = pacman использует текущий список пакетов хоста. Перед установкой можно обновить всю систему.
ui-package-signature = Подпись пакета не прошла проверку.
ui-package-keyring = Выполните эту команду в терминале хоста для обновления набора ключей и повторите попытку.
ui-package-untrusted-note = Повторите позже или проверьте, нет ли подмены данных на пути от хоста до nginx.org.
ui-package-upgrading = Обновление системы и установка { $name }…
ui-package-upgrade-running = Обновление системы…
ui-package-upgrade-note = Обновление на хосте продолжится после ухода со страницы или отключения.
ui-package-upgraded = Система обновлена.
ui-package-upgraded-installed = Система обновлена. Установка и запуск { $name } завершены.
ui-package-reboot = Если ядро обновилось, перезагрузите хост для перехода на новое ядро.
ui-package-updating = Обновление { $name }…
ui-package-updated = Обновление { $name } завершено.
ui-package-nginx-restart = nginx перезапустится после успешной проверки новой версии командой nginx -t.
ui-package-fail2ban-restart = После обновления fail2ban перезапустится. Действующие блокировки сохранятся.
ui-package-nginx-invalid = nginx обновлён до { $version }, но конфигурация не прошла nginx -t. Перезапуск не выполнен.
ui-package-nginx-old = Запросы обслуживает прежняя версия. Исправьте конфигурацию и перезапустите nginx в разделе «Службы».
ui-include-needed = Основная конфигурация не включает каталог сайтов Rokan.
ui-include-reverted = Новая конфигурация не прошла nginx -t. Исходный nginx.conf восстановлен.
activity-management-interrupted = { $name } · { $action } · { $target } · Операция прервана. Результат неизвестен.
activity-management-started = { $name } · { $action } · { $target } · Запущено
manage-package-upgrade = Обновить систему
manage-package-upgrade-install = Обновить систему и установить
manage-install-failed-upgrade-required = Есть ожидающие обновления системы. Установка отдельного пакета может привести к частичному обновлению. Сначала обновите систему.
manage-check-failed-other = Не удалось проверить обновления. Подробности в выводе.
manage-update-failed-other = Ошибка обновления. Подробности в выводе.
ui-sync-open = Синхр. ввода
ui-sync-title =
    { $n ->
        [one] Синхронизировать ввод для { $n } сеанса?
        [few] Синхронизировать ввод для { $n } сеансов?
        [many] Синхронизировать ввод для { $n } сеансов?
       *[other] Синхронизировать ввод для { $n } сеансов?
    }
ui-sync-local = Локальные сеансы
ui-sync-remote = Удалённые сеансы
ui-sync-start = Начать синхронизацию
ui-sync-active =
    { $n ->
        [one] Синхронизация · Сеансов { $n }
        [few] Синхронизация · Сеансов { $n }
        [many] Синхронизация · Сеансов { $n }
       *[other] Синхронизация · Сеансов { $n }
    }
ui-sync-edit = Изменить получателей…
ui-sync-stop = Остановить синхронизацию
ui-sync-stale = Сеансы изменились. Проверьте получателей и повторите попытку.
ui-quick-name = Имя
ui-quick-click = При нажатии
ui-quick-fill = Вставить
ui-quick-direct = Запустить сразу
ui-quick-group-help = Выберите группу или введите новое имя.
ui-panel-commands = Команды
ui-quick-filter = Фильтр команд
ui-quick-target = Отправить в { $name }
ui-quick-empty = Нет быстрых команд
ui-quick-empty-note = Сохраните частые команды для вставки или запуска одним нажатием.
ui-quick-create = Добавить быструю команду…
ui-quick-no-results = Нет подходящих команд
ui-quick-multiline = Команды с переносами строк или управляющими символами можно вставить только в командную строку.
ui-keep-off-short = Сохранение сеанса: выкл.
ui-shot-troubleshoot = Диагностика
ui-monitor-interface-count =
    { $n ->
        [one] Интерфейсов { $n }
        [few] Интерфейсов { $n }
        [many] Интерфейсов { $n }
       *[other] Интерфейсов { $n }
    }
ui-search-reveal = Показать в панели файлов
ui-search-disk =
    { $percent ->
        [one] Диск занят на { $percent }
        [few] Диск занят на { $percent }
        [many] Диск занят на { $percent }
       *[other] Диск занят на { $percent }
    }
ui-search-memory =
    { $percent ->
        [one] Память занята на { $percent }
        [few] Память занята на { $percent }
        [many] Память занята на { $percent }
       *[other] Память занята на { $percent }
    }
ui-log-export-failed = Не удалось экспортировать журнал диагностики
ui-empty-configs =
    { $n ->
        [one] Найдено конфигураций { $n }
        [few] Найдено конфигураций { $n }
        [many] Найдено конфигураций { $n }
       *[other] Найдено конфигураций { $n }
    }
ui-welcome-configs =
    { $n ->
        [one] Конфигураций { $n }
        [few] Конфигураций { $n }
        [many] Конфигураций { $n }
       *[other] Конфигураций { $n }
    }
hosts-column-kernel = Версия ядра
ui-host-load = Нагрузка за 1 / 5 / 15 мин { $values }
ui-running-for = Время работы { $time }
ui-monitor-partial = Другие показатели обновляются. Подключение SSH активно.
ui-monitor-updated =
    { $seconds ->
        [one] Обновлено { $seconds } с назад
        [few] Обновлено { $seconds } с назад
        [many] Обновлено { $seconds } с назад
       *[other] Обновлено { $seconds } с назад
    }
ui-monitor-stopped =
    { $seconds ->
        [one] Обновления остановлены { $seconds } с назад
        [few] Обновления остановлены { $seconds } с назад
        [many] Обновления остановлены { $seconds } с назад
       *[other] Обновления остановлены { $seconds } с назад
    }
ui-monitor-fetching = Сбор данных мониторинга
ui-monitor-error-row = Данные недоступны · { $reason }
ui-transfers-total-progress =
    { $percent ->
        [one] Общий прогресс { $percent }
        [few] Общий прогресс { $percent }
        [many] Общий прогресс { $percent }
       *[other] Общий прогресс { $percent }
    }
activity-detail-key = Ключ SSH { $key }
activity-detail-alert = Тревога
activity-disk-usage =
    { $percent ->
        [one] { $name } · { $path } занято { $percent }
        [few] { $name } · { $path } занято { $percent }
        [many] { $name } · { $path } занято { $percent }
       *[other] { $name } · { $path } занято { $percent }
    }
ui-tray-quit = Завершить Rokan
ui-tray-lock-disabled = Сначала задайте пароль блокировки в настройках.
ui-tray-today =
    { $n ->
        [one] Вызовов сегодня { $n }
        [few] Вызовов сегодня { $n }
        [many] Вызовов сегодня { $n }
       *[other] Вызовов сегодня { $n }
    }
ui-lock-notifications =
    { $n ->
        [one] Уведомлений { $n }
        [few] Уведомлений { $n }
        [many] Уведомлений { $n }
       *[other] Уведомлений { $n }
    }
ui-auto-collapse-hint = При нехватке места сворачивать сначала сведения, затем боковую панель
ui-pin-metrics-hint = Перетащите для сортировки · 1–3 показателя
ui-pin-preview = Предпросмотр
ui-pin-preview-hint = Обновляется при изменении настроек
ui-pin-example = Пример
ui-pin-zoom = Увеличение в 3 раза
ui-pin-minimum = Оставьте хотя бы один показатель
ui-pin-position = { $name }, позиция { $n }
ui-pin-left-right = Слева направо
ui-pin-outer-inner = От внешнего к внутреннему
ui-settings-font-size = Размер шрифта
ui-scrollback-hint = От 1 000 до 100 000 с шагом 1 000
    .windows = 1 000–100 000 · Шаг 1 000
ui-osc52-write-hint = Разрешает программам хоста (tmux, vim) запись в буфер обмена этого Mac.
    .windows = Разрешает программам хоста (tmux, vim) запись в буфер обмена этого компьютера.
    .linux = Разрешает программам хоста (tmux, vim) запись в буфер обмена этого компьютера.
ui-shortcut-window = Окно и панели
ui-shortcut-zoom = Масштаб
ui-shortcut-panes = Вкладки и панели
ui-shortcut-focused = Когда терминал в фокусе
ui-shortcut-default = По умолчанию { $key }
ui-about-software = Обновление ПО
ui-about-credits = Лицензии и благодарности
ui-about-license = Лицензия
ui-about-license-hint = Rokan распространяется по лицензии GPL-3.0
ui-about-view-license = Открыть лицензию
ui-about-components = Компоненты с открытым кодом
ui-about-components-missing = Список компонентов с открытым кодом для этой версии ещё не опубликован
ui-about-view-all = Показать все
ui-key-state-deployed = Добавлен на хост
ui-key-related = Хосты
ui-key-source = Источник
ui-key-private = Закрытый ключ
keys-source-generated = Создан в Rokan
keys-source-imported = Импортирован из файла
keys-source-unknown = Неизвестно
keys-encrypted = Зашифр.
ui-known-host-type = Тип ключа
ui-copy-fingerprint = Копировать отпечаток
ui-security-set-warning = В прежних копиях связки ключей главный ключ остаётся без защиты паролем. Если вы забудете пароль, вернуть данные для входа можно будет только с ключом восстановления.
    .windows = В прежних копиях учётных данных Windows главный ключ остаётся без защиты паролем. Если вы забудете пароль, вернуть данные для входа можно будет только с ключом восстановления.
    .linux = В прежних копиях связки ключей главный ключ остаётся без защиты паролем. Если вы забудете пароль, вернуть данные для входа можно будет только с ключом восстановления.
ui-backup-restore-question = Восстановить из копии?
ui-editor-test-via = Через { $jump }
ui-import-commit = Импортировать выбранные хосты
import-status-create = Будет импортировано
import-status-existing = Уже есть, будет пропущено
import-status-overwrite = Уже есть, будет перезаписано
import-status-skip = Будет пропущено
import-status-user = Будет импортировано. При подключении введите имя пользователя.
import-status-key = Будет импортировано. Закрытый ключ отсутствует. Выберите ключ при подключении.
import-status-match = Условие Match не поддерживается
ui-prompt-hostkey-note = Первое подключение к «{ $name }». Отпечаток хоста не сохранён. Прежде чем доверять хосту, сверьте отпечаток с администратором сервера.
ui-prompt-hostkey-save = При подтверждении доверия отпечаток хоста сохранится
ui-hostkey-changed-title = Отпечаток хоста изменился
ui-hostkey-changed-note = Отпечаток «{ $name }» отличается от сохранённого. Возможно, ключ хоста сменился или кто-то выдаёт себя за хост. Сверьте новый отпечаток с администратором сервера.
ui-hostkey-saved = Сохранено { $date }
ui-login-no-password = Для хоста нет сохранённого пароля.
login-rejected = Хост отклонил испробованные способы входа
login-incomplete = Аутентификация не завершена
ui-host-login-reason = Ошибка входа · { $reason }
ui-host-authenticating = Аутентификация
ui-session-lost = Отключено
ui-session-keeping = Сохранение сеанса включено
ui-session-retry = Переподключиться
ui-session-retry-now = Подключиться снова
ui-session-retry-failed = Ошибка переподключения
ui-session-retry-note = { $reason }. Вывод терминала сохранён. Ввод временно недоступен.
ui-import-wildcards = Конфигурации с масками нельзя импортировать как отдельные хосты
ui-transfers-filter = Фильтр передач
ui-transfers-status = Статус
ui-transfers-connection = Подключение
ui-transfers-reuse = Общее подключение SSH
ui-transfers-progress = Прогресс
ui-transfers-transferred = Передано
ui-transfers-resolve = Разрешить конфликт…
ui-transfers-replace = Заменить файл
ui-transfers-conflict-download = Скачиваемый файл
ui-transfers-conflict-upload-note = В удалённой папке { $path } уже есть такой файл. Замену при отправке нельзя отменить.
ui-transfers-conflict-download-note = В локальной папке { $path } уже есть такой файл. Замену при скачивании нельзя отменить.
ui-forwards-filter = Фильтр пробросов
ui-forwards-all = Все пробросы портов
ui-forwards-start-all = Запустить все
ui-forwards-stop-all-idle = Подключения через эти порты закроются.
ui-forwards-quoted = «{ $name }»
ui-forwards-disconnected = Хост отключён
ui-forward-disconnect = При отключении
ui-forward-types = Типы проброса портов
ui-forward-occupied = Использует «{ $name }»
ui-forward-occupied-port =
    { $port ->
        [one] Локальный порт { $port } занят. Перед сохранением выберите другой.
        [few] Локальный порт { $port } занят. Перед сохранением выберите другой.
        [many] Локальный порт { $port } занят. Перед сохранением выберите другой.
       *[other] Локальный порт { $port } занят. Перед сохранением выберите другой.
    }
containers-stop-ports =
    { $extra ->
        [one] Сервисы контейнера остановятся. Подключения через порт { $extra } закроются.
        [few] Сервисы контейнера остановятся. Подключения через порт { $extra } закроются.
        [many] Сервисы контейнера остановятся. Подключения через порт { $extra } закроются.
       *[other] Сервисы контейнера остановятся. Подключения через порт { $extra } закроются.
    }
containers-stop-button = Остановить контейнер
containers-down-networks = { " " }Среди удаляемых сетей проекта — { $names }.
containers-down-volumes = { " " }Среди сохраняемых именованных томов — { $names }.
containers-image-in-use = Используется в { $names }. Сначала удалите контейнеры.
containers-network-in-use =
    { $n ->
        [one] Подключено контейнеров — { $n }. Перед удалением сети отключите или удалите их.
        [few] Подключено контейнеров — { $n }. Перед удалением сети отключите или удалите их.
        [many] Подключено контейнеров — { $n }. Перед удалением сети отключите или удалите их.
       *[other] Подключено контейнеров — { $n }. Перед удалением сети отключите или удалите их.
    }
ui-container-project = Проект Compose
ui-container-cleanup = Очистить
ui-container-no-users = Нет
ui-container-volume-count =
    { $n ->
        [one] Томов { $n } · Занято { $used }
        [few] Томов { $n } · Занято { $used }
        [many] Томов { $n } · Занято { $used }
       *[other] Томов { $n } · Занято { $used }
    }
ui-container-volume-hint = «—» означает, что драйвер не сообщает размер
ui-container-offline = Нет связи с { $host }
ui-container-last = Последнее подключение { $when }. Подключитесь для просмотра контейнеров.
ui-container-connect = Подключитесь для просмотра контейнеров.
ui-container-image-hint = Введите репозиторий и тег. Тег по умолчанию — latest.
ui-container-layers-progress =
    { $n ->
        [one] Слоёв { $n } · Готово { $done }
        [few] Слоёв { $n } · Готово { $done }
        [many] Слоёв { $n } · Готово { $done }
       *[other] Слоёв { $n } · Готово { $done }
    }
ui-container-layer-exists = Уже есть
ui-container-layer-done = Готово
ui-container-layer-download = Скачивание
ui-container-layer-wait = Ожидание
ui-container-layer-extract = Распаковка
ui-container-layer-verify = Проверка
ui-container-layer-downloaded = Загружено
ui-container-pull-failed = Ошибка загрузки. Проверьте репозиторий и тег. Для частного репозитория сначала выполните docker login на хосте.
ui-container-pull-tag = Тег { $tag } не найден. Проверьте тег. Для частного репозитория выполните docker login на хосте.

error-cloud-locked = Rokan заблокирован. Сначала разблокируйте его.
error-cloud-unauthorized = Вход больше не действителен. Войдите заново.
error-cloud-too-large = Резервная копия превышает лимит в 64 МиБ.
error-cloud-rate-limited = Слишком много запросов. Повторите позже.
error-cloud-not-found = Копия или сопряжение больше недоступны.
error-cloud-server = Облачная служба недоступна.
error-cloud-network = Не удалось подключиться к облачной службе.
error-cloud-format = Неверные облачные данные или код сопряжения.
error-cloud-storage = Нет доступа к сохранённому облачному сеансу.
error-cloud-login = Ссылка для входа недействительна или устарела.
error-cloud-changed = Данные изменились во время копирования. Повторите попытку.
error-access-paused = Действие ключа доступа приостановлено.
error-cloud-upgrade = Облачная служба больше не поддерживает эту версию.
error-cloud-quota = Достигнут лимит облачных копий.
error-cloud-plan = Нужна подписка.
error-cloud-backup-missing = Копия не найдена.
error-cloud-busy-no-delay = Все каналы передачи заняты. Повторите чуть позже.
error-cloud-busy =
    { $seconds ->
        [one] Все каналы передачи заняты. Повторите через { $seconds } с.
        [few] Все каналы передачи заняты. Повторите через { $seconds } с.
        [many] Все каналы передачи заняты. Повторите через { $seconds } с.
       *[other] Все каналы передачи заняты. Повторите через { $seconds } с.
    }
error-cloud-invalid-code = Код входа истёк или недействителен. Войдите снова.
error-cloud-corrupt = Копия повреждена. Попробуйте другую версию.
error-cloud-invalid-device = Имя устройства отклонено. Проверьте имя и повторите попытку.
error-cloud-invalid-backup = Сервер не смог проверить файл копии.
error-cloud-invalid-pairing = Неверные данные сопряжения. Начните сопряжение заново.
error-cloud-bad-request = Сервер отклонил формат запроса.
error-cloud-refresh = Копия отправлена, но список не обновился. Обновите список ещё раз.
ui-cloud-account = Учётная запись и копии
ui-cloud-login = Войти…
ui-cloud-signout = Выйти
ui-cloud-retry-signout = Повторить выход
ui-cloud-signed-out = Вход не выполнен
ui-cloud-intro = Автоматическое зашифрованное копирование хостов, ключей, учётных данных и настроек. Все функции доступны и без учётной записи.
ui-cloud-signed-in = Вход выполнен на этом Mac
    .windows = Вход выполнен на этом компьютере
    .linux = Вход выполнен на этом компьютере
ui-cloud-encryption = Сквозное шифрование
ui-cloud-method = Шифрование
ui-cloud-enabled = Включено
ui-cloud-method-note = Копии шифруются на этом Mac до отправки. Rokan не может их прочитать.
    .windows = Копии шифруются на этом компьютере до отправки. Rokan не может их прочитать.
    .linux = Копии шифруются на этом компьютере до отправки. Rokan не может их прочитать.
ui-cloud-recover = Восстановление данных
ui-cloud-recover-note = Для получения главного ключа на новом устройстве нужен ключ восстановления или устройство, на котором выполнен вход. Без них расшифровать копии невозможно.
ui-cloud-backup = Облачная копия
ui-cloud-auto = Автоматические копии
ui-cloud-auto-note = Изменения сохраняются после 10 минут бездействия, не чаще раза в час. При блокировке Rokan копирование приостанавливается.
ui-cloud-last = Последняя копия
ui-cloud-now = Создать копию
ui-cloud-uploading = Создание копии…
ui-cloud-success = { $time } · Успешно
ui-cloud-failed = { $time } · Ошибка
ui-cloud-skipped = { $time } · Не отправлено
ui-cloud-never = Копий пока нет
ui-cloud-retry-at =
    { $n ->
        [one] Повтор в { $time } · Попытка { $n } из 3
        [few] Повтор в { $time } · Попытка { $n } из 3
        [many] Повтор в { $time } · Попытка { $n } из 3
       *[other] Повтор в { $time } · Попытка { $n } из 3
    }
ui-cloud-on-change = Rokan повторит попытку при изменении данных.
ui-cloud-current = Копия актуальна · Нет изменений
ui-cloud-expired = Сеанс истёк · Облачное копирование приостановлено
ui-cloud-sign-in-again = Войти снова…
ui-cloud-history = Облачные копии
ui-cloud-five =
    { $n ->
        [one] { $n } / 5
        [few] { $n } / 5
        [many] { $n } / 5
       *[other] { $n } / 5
    }
ui-cloud-empty = Облачных копий пока нет.
ui-cloud-retention = До 5 копий на учётную запись. Rokan хранит 4 версии последнего загруженного набора данных и последнюю версию каждого другого набора.
ui-cloud-other = Другие устройства
ui-cloud-old-key = Нужен прежний ключ восстановления
ui-cloud-restore-row = Восстановить…
ui-cloud-delete = Удалить эту копию
ui-cloud-delete-title = Удалить эту облачную копию?
ui-cloud-delete-note = { $time } · { $device } · Отменить нельзя
ui-cloud-devices = Другие устройства
ui-cloud-add = Добавить устройство
ui-cloud-add-open = Добавить устройство…
ui-cloud-add-note = Передайте главный ключ на новое устройство с помощью кода сопряжения без ввода 24 слов
ui-cloud-login-title = Войти в Rokan
ui-cloud-login-password = Для входа подтвердите пароль блокировки
ui-cloud-finishing = Завершение входа…
ui-cloud-wait = Ожидание входа
ui-cloud-wait-note = Страница входа открыта в основном браузере. Ссылка действует 10 минут.
ui-cloud-reopen = Открыть снова
ui-cloud-open-failed = Не удалось открыть страницу входа. Перезапустите браузер.
ui-cloud-pair-password = Код сопряжения передаст новому устройству главный ключ. Сначала введите пароль блокировки.
ui-cloud-pair-note = На новом устройстве войдите в ту же учётную запись Rokan. Выберите «Восстановить из облака» → «Использовать код сопряжения». Отсканируйте QR-код или введите код ниже.
ui-cloud-qr = QR-код сопряжения
ui-cloud-number = Номер сопряжения
ui-cloud-key = Ключ
ui-cloud-remaining = Действует 10 минут, одноразовый · Осталось { $time }
ui-cloud-copy = Копировать код сопряжения
ui-cloud-copy-link = Копировать ссылку
ui-cloud-copy-failed = Не удалось скопировать в буфер обмена. Повторите попытку.
ui-cloud-timeout = Время входа истекло
ui-cloud-timeout-note = Запрос на вход действует 10 минут
ui-cloud-restart-login = Войти снова
ui-cloud-welcome = Выполнен вход как { $email }
ui-cloud-other-data = В учётной записи есть данные другого устройства. Выберите на нём «Добавить устройство» для сопряжения и восстановления.
ui-cloud-upgrade = Нужно обновление · Облачное копирование приостановлено
ui-cloud-upgrade-note = Облачные службы больше не поддерживают эту версию
ui-cloud-quota = Достигнут лимит облачных копий
ui-cloud-quota-note = Достигнут лимит отправки · Следующая копия доступна после { $time }
ui-cloud-manage = Управление копиями
ui-cloud-paused = { $time } · Пауза
ui-cloud-failure = Ошибка копирования · { $reason }
ui-cloud-done = Копия создана · { $time }
ui-cloud-off = Автокопирование отключено
ui-cloud-notice = Ошибка облачного копирования
ui-cloud-notice-note = 3 ошибки подряд · { $reason }
ui-cloud-attention = Требует внимания
ui-cloud-local = Данные на этом Mac
    .windows = Данные на этом компьютере
    .linux = Данные на этом компьютере
ui-cloud-learn = Подробнее
ui-cloud-in-backup = Эта копия
ui-cloud-on-mac = На этом Mac
    .windows = На этом компьютере
    .linux = На этом компьютере
ui-cloud-hosts = Хосты
ui-cloud-keys = Ключи SSH
ui-cloud-secrets = Данные для входа
ui-cloud-commands = Быстрые команды
ui-cloud-replace = Все данные на этом Mac будут заменены. Для завершения восстановления закройте и снова откройте Rokan. Текущие данные сохранятся автоматически. Отменить восстановление можно в течение 7 дней.
    .windows = Все данные на этом компьютере будут заменены. Для завершения восстановления закройте и снова откройте Rokan. Текущие данные сохранятся автоматически. Отменить восстановление можно в течение 7 дней.
    .linux = Все данные на этом компьютере будут заменены. Для завершения восстановления закройте и снова откройте Rokan. Текущие данные сохранятся автоматически. Отменить восстановление можно в течение 7 дней.
ui-cloud-restart = Для завершения восстановления закройте и снова откройте Rokan.
ui-cloud-restart-more = Восстановить…
ui-cloud-restart-confirm = Восстановить
ui-cloud-different = Другой главный ключ · Отдельные данные
ui-cloud-restart-account = При восстановлении выполняется выход из учётной записи. Для автоматического копирования войдите снова.
ui-cloud-undo-words = Для отмены восстановления потребуются текущие слова восстановления этого Mac.
    .windows = Для отмены восстановления потребуются текущие слова восстановления этого компьютера.
    .linux = Для отмены восстановления потребуются текущие слова восстановления этого компьютера.
ui-cloud-restored = Восстановлено из копии · { $source }
ui-cloud-saved = Прежние данные сохранены. Отменить восстановление можно в течение 7 дней.
ui-cloud-dismiss = Понятно
ui-cloud-undo = Отменить…
ui-cloud-undo-title = Отменить это восстановление?
ui-cloud-undo-note = Вернуть прежние данные ({ $time }) и перезапустить Rokan. Текущие данные сохранятся в локальной копии.
ui-cloud-undo-confirm = Отменить и перезапустить
ui-cloud-keys-paused =
    { $n ->
        [one] Приостановлено ключей доступа из копии — { $n }
        [few] Приостановлено ключей доступа из копии — { $n }
        [many] Приостановлено ключей доступа из копии — { $n }
       *[other] Приостановлено ключей доступа из копии — { $n }
    }
ui-cloud-keys-check = Перед включением проверьте область доступа
ui-cloud-keys-enable = Включить все
ui-cloud-key-paused = Приостановлено
ui-cloud-key-enable = Включить
ui-cloud-restore = Восстановить из облака
ui-cloud-restore-open = Восстановить из облака…
ui-cloud-switch-account = Сменить учётную запись
ui-cloud-owner = Облачные копии { $email }
ui-cloud-downloading = Скачивание копии ({ $size })…
ui-cloud-no-key = На устройстве пока нет главного ключа этой копии.
ui-cloud-restore-password = Для открытия облачной копии введите пароль блокировки этого Mac.
    .windows = Для открытия облачной копии введите пароль блокировки этого компьютера.
    .linux = Для открытия облачной копии введите пароль блокировки этого компьютера.
ui-cloud-enter-words = Ввести ключ восстановления
ui-cloud-use-code = Использовать код сопряжения
ui-cloud-code = Код сопряжения
ui-cloud-code-note = На устройстве, где выполнен вход, выберите «Настройки» → «Учётная запись и копии» → «Добавить устройство».
ui-cloud-scan = Сканировать QR-код…
ui-cloud-invalid-pair = Код сопряжения неверен, устарел или уже использован. Создайте новый на другом устройстве.
ui-cloud-shot-timeout = Время сетевого подключения истекло.
ui-close-other-tabs = Закрыть другие вкладки
ui-close-left-tabs = Закрыть вкладки слева
ui-close-right-tabs = Закрыть вкладки справа
ui-manage-choose = Выбрать хост
ui-manage-no-hosts = Хостов пока нет
ui-manage-no-hosts-note = Создайте хост для управления службами, заданиями, журналами, межсетевыми экранами и сайтами.
ui-manage-add = Новый хост
ui-manage-select-host = Выберите хост
ui-manage-select-note = Выберите хост для управления слева вверху.
ui-recovery-reminder = Сначала сохраните ключ восстановления
ui-recovery-reminder-note = Облачные копии шифруются на этом Mac до отправки. Rokan не может их прочитать. Если не осталось устройств, на которых выполнен вход, открыть копии на новом Mac можно только ключом восстановления из 24 слов.
    .windows = Облачные копии шифруются на этом компьютере до отправки. Rokan не может их прочитать. Если не осталось устройств, на которых выполнен вход, открыть копии на новом компьютере можно только ключом восстановления из 24 слов.
    .linux = Облачные копии шифруются на этом компьютере до отправки. Rokan не может их прочитать. Если не осталось устройств, на которых выполнен вход, открыть копии на новом компьютере можно только ключом восстановления из 24 слов.
ui-recovery-reminder-show = Показать ключ восстановления

ui-tip-local-terminal = Открывает оболочку на этом Mac без SSH.
    .windows = Открывает оболочку на этом компьютере без SSH.
    .linux = Открывает оболочку на этом компьютере без SSH.
ui-tip-cert-issue = Выпускает сертификат через Let's Encrypt. При проверке файлом действует автопродление.
ui-tip-cert-upload = Импортирует цепочку сертификатов и закрытый ключ без автопродления.
ui-tip-cert-renew = Запрашивает новый сертификат и пытается перечитать конфигурацию nginx, если он запущен и использует этот сертификат.
ui-tip-cert-replace = Заменяет сертификат загруженным. Автопродление выданного сертификата прекращается.
ui-tip-cert-delete = Удаляет сертификат и ключ с хоста. Пока сайт использует сертификат, удаление недоступно.
ui-tip-jail-readonly = Здесь правило доступно только для просмотра.
ui-tip-forward-bind = 127.0.0.1 слушает локальную петлю, 0.0.0.0 — все интерфейсы IPv4. Удалённой привязкой управляет GatewayPorts.
ui-tip-forward-access = Доступ зависит от адреса привязки. Для удалённого проброса действует и настройка GatewayPorts на сервере.
ui-tip-jump = Сначала подключается к промежуточному хосту, затем к целевому (ProxyJump).
ui-tip-proxy = Подключается к хосту через прокси HTTP или SOCKS5.
ui-tip-keepalive = Периодически отправляет сигналы для сохранения соединения при бездействии.
ui-tip-encoding = Меняйте только при искажении текста с хоста.
ui-tip-startup = Автоматически вводится и отправляется в каждой новой оболочке.
ui-tip-auth-order = Проверяются по порядку до первого успеха.
ui-tip-forward-agent = Включайте только на доверенных хостах. Пользователь root на хосте сможет использовать ваши ключи.
ui-tip-deployments = Записи об открытых ключах, добавленных в authorized_keys на хосте.
ui-tip-col-load = Средняя нагрузка за минуту. Сравните с числом ядер CPU.
ui-tip-col-latency = Время прохождения запроса SSH keepalive и ответа.
ui-tip-col-network = Текущая скорость скачивания и отправки.
ui-tip-col-auth = Способ аутентификации при подключении.
ui-tip-col-uptime = Время с последней загрузки.
ui-tip-col-mode = Биты прав Unix, например rwxr-xr-x (владелец, группа, остальные).
ui-tip-col-owner = Имя или числовой ID владельца файла.
ui-tip-col-pid = Идентификатор процесса (PID).
ui-tip-col-threads = Число потоков процесса.
ui-tip-col-state = Состояние процесса — выполнение, сон, ожидание диска, зомби и др.
ui-tip-col-command = Записанная команда запуска процесса. Длинные команды могут быть обрезаны.
ui-tip-jail-attempts = Число ошибок за интервал, после которого срабатывает блокировка.
ui-tip-jail-window = Интервал подсчёта ошибок.
ui-tip-jail-duration = Срок блокировки адреса.
ui-tip-jail-source = Источник журнала для срабатывания правила, например SSH или сайт.
ui-tip-fw-listener = Процесс, прослушивающий этот порт.
ui-tip-fw-current = Правило разрешает текущее подключение SSH. Удаление может лишить вас доступа.
ui-tip-fw-raw = Исходный текст правила межсетевого экрана, только для чтения.
ui-tip-stat-slow = Пути с пятью и более запросами, от самых медленных по среднему времени.
ui-tip-fw-allow = Пропускает подходящие подключения.
ui-tip-fw-deny = Блокирует без ответа. У другой стороны истекает время ожидания.
ui-tip-fw-reject = Возвращает отказ, поэтому другая сторона сразу получает ошибку.
ui-tip-fw-limit = Ограничивает частоту новых подключений от каждого источника. Лишние отклоняются.
ui-tip-fw-drop = Отбрасывает пакеты без ответа.
ui-tip-fw-direction = Входящие подключения направлены к хосту, исходящие — от него.
ui-tip-fw-zone = Зона — группа правил firewalld. Зона по умолчанию действует на интерфейсах без своей зоны.
ui-tip-fw-policy = Действие при отсутствии совпадающих правил.
ui-tip-fw-nat = Перенаправляет трафик внешнего порта на этот или другой хост независимо от проброса SSH.
ui-tip-fw-external = Порт для подключения клиентов.
ui-tip-jail-recidive = Продлевает блокировку при повторных нарушениях (fail2ban recidive).
ui-tip-jail-manual = Блокировки, добавленные вручную без срабатывания по журналу.
ui-tip-jail-allow = fail2ban никогда не блокирует адреса из списка разрешений.
ui-tip-root-keys = Отключает вход root по паролю и с интерактивным вводом. Вход по ключу остаётся доступен.
ui-tip-kbd = Интерактивная аутентификация, часто с PAM или вторым фактором.
ui-tip-sshd-match = Блоки Match переопределяют значения для пользователя или адреса источника.
ui-tip-issue-http = Размещает проверочный файл на порту 80. Поддерживает автопродление, но не домены с маской.
ui-tip-issue-dns = Проверяет через запись DNS TXT. Поддерживает домены с маской.
ui-tip-issue-platform = При ручной проверке для каждого продления нужна новая запись. Cloudflare может добавлять записи и продлевать автоматически.
ui-tip-issue-staging = Использует тестовую среду Let's Encrypt. Тестовые сертификаты не считаются доверенными и не расходуют рабочий лимит.
ui-tip-cert-test = Пробный запуск продления Certbot без замены сертификата.
ui-tip-cert-force = Продлевает досрочно. Учитывается в лимите выдачи.
ui-tip-cert-issuer = Центр сертификации (CA), выдавший сертификат.
ui-tip-site-proxy = Передаёт запросы внутреннему сервису, например приложению на хосте.
ui-tip-site-static = Отдаёт файлы прямо из каталога сайта.
ui-tip-site-redirect = Перенаправляет посетителей на другой URL.
ui-tip-redirect-301 = Для постоянного переезда. Браузеры и поисковые системы могут кешировать перенаправление.
ui-tip-redirect-302 = Для временного переноса с сохранением исходного URL.
ui-tip-redirect-keep = Сохраняет исходный путь и строку запроса.
ui-tip-real-ip = Определяет IP посетителя по X-Forwarded-For доверенных прокси или CF-Connecting-IP от Cloudflare.
ui-tip-origin-direct = Запросы поступают прямо в nginx. Адрес клиента совпадает с адресом посетителя.
ui-tip-mcp = Инструменты ИИ, например Claude Code, могут вызывать Rokan через локальную точку доступа MCP.
ui-tip-cli = Локальная служба команды rokan. Для аутентификации используется ROKAN_KEY.
ui-tip-ai-key = Учётные данные локальных инструментов ИИ с ограниченной областью доступа.
ui-tip-ai-scope = Хосты, доступные ключу, включая добавленные в выбранную группу.
ui-tip-key-paused = При другом ID устройства восстановленные ключи приостанавливаются. Перед включением проверьте доступ.
ui-tip-call-unknown = Команда отправлена без получения результата. Возможно, она выполнена или ещё выполняется.
ui-tip-call-denied = Вызов запрещён правами или областью доступа ключа.
ui-tip-secrets = Хранит учётные данные платформ, например токены Cloudflare, и передаёт их разрешённым командам в переменных окружения.
ui-tip-option-meta = Добавляет префикс Esc к сочетаниям с Option для vim, emacs и других программ.
    .windows = Добавляет префикс Esc к сочетаниям с Alt для vim, emacs и других программ.
    .linux = Добавляет префикс Esc к сочетаниям с Alt для vim, emacs и других программ.
ui-tip-recovery = 24 слова для возврата главного ключа при смене устройства или потере пароля блокировки.
ui-tip-known-hosts = Хосты с подтверждённым отпечатком. При его изменении появится предупреждение.
ui-tip-col-fingerprint = Хеш SHA256 открытого ключа для проверки подлинности.
ui-tip-limit = Для CPU и памяти оповещение срабатывает через 60 секунд превышения порога. Диск проверяется при каждом опросе. 0 отключает оповещения.
ui-tip-swap = При нехватке физической памяти страницы размещаются в области подкачки.
ui-tip-load = Средняя нагрузка за 1, 5 и 15 минут. Сравните с числом ядер CPU.
ui-tip-files-follow = Панель файлов следует за текущим каталогом терминала.
ui-tip-journal = Единый журнал systemd для служб и системных сообщений.
ui-tip-unit-static = Статические юниты нельзя напрямую включить в автозапуск. Обычно их запускают другие юниты.
ui-tip-dangling = Образ без имени репозитория или тега. Контейнеры ещё могут его использовать.
ui-tip-compose-down = Останавливает и удаляет контейнеры и сети проекта. Тома сохраняются.
ui-tip-compose-rebuild = Собирает образы по конфигурации Compose и запускает контейнеры, при необходимости создавая их заново.
ui-tip-image-update = Загружает последний образ с этим тегом. Запущенные контейнеры не меняются.
ui-tip-container-forward = Пробрасывает порт контейнера на локальный порт через SSH.
ui-tip-anonymous-volume = Тома, созданные вместе с контейнером без указания имени.
ui-tip-health = Внутренняя проверка контейнера. Сбой означает неисправность сервиса.
ui-tip-container-enter = Открывает терминал в контейнере (docker exec).
ui-tip-bench-ratio = Отношение оценки всех ядер к оценке одного ядра. Чем ближе к числу ядер, тем лучше масштабирование.
ui-tip-host-terminal = Подключается к хосту и открывает сеанс терминала.
ui-tip-host-files = Просмотр и передача файлов на этом хосте.
ui-tip-host-forward = Создаёт проброс портов для этого хоста.
ui-tip-key-unused = Этот ключ не используется ни для одного хоста.
ui-tip-key-pending = Нет активных проверенных развёртываний.
ui-tip-key-deployed = Хотя бы на одном хосте есть проверенный развёрнутый ключ, который не был отозван.
ui-tip-key-weak = Политика исключает все ключи DSA и ключи RSA короче 3072 бит. Создайте новый ключ.
ui-tip-command-bar = Измените команду под терминалом и нажмите Return для отправки.
    .windows = Измените команду под терминалом и нажмите Enter для отправки.
    .linux = Измените команду под терминалом и нажмите Enter для отправки.
ui-tip-end-session = Завершает сохранённый сеанс на хосте и останавливает программы в нём.
ui-tip-duplicate-session = Открывает то же подключение в новой вкладке.
ui-tip-forward-listen = Адрес для приёма подключений.
ui-tip-forward-target = Адрес назначения перенаправляемого трафика.
ui-tip-stat-pv = Запросы страниц с кодом ниже 400 без учёта известных роботов.
ui-tip-stat-uv = Оценка числа уникальных пар IP и User-Agent без учёта известных роботов.
ui-tip-stat-ips = Оценка числа уникальных IP источников без учёта известных роботов.
ui-tip-level-alert = Для CPU и памяти оповещение включается через 60 секунд выше порога и снимается через 60 секунд на уровне порога или ниже. Диск оценивается при каждом опросе.
ui-tip-proc-end = Отправляет TERM для штатного завершения.
ui-tip-proc-kill = Отправляет KILL для немедленной остановки без очистки.
ui-tip-bar-high = Загрузка не ниже 75%, но ещё не достигла порога оповещения.
ui-tip-bar-alert = Загрузка достигла порога оповещения.

ui-import-source-finalshell = FinalShell
ui-import-source-json = JSON

ui-local-shell = Локальная оболочка
ui-local-shell-hint = Автоматически: если установлен PowerShell 7, используется pwsh, иначе Windows PowerShell
ui-local-shell-auto = Автоматически
ui-local-shell-powershell = Windows PowerShell
ui-local-shell-cmd = Командная строка
ui-local-shell-wsl = WSL

ui-container-duration-second =
    { $n ->
        [one] { $n } секунда
        [few] { $n } секунды
        [many] { $n } секунд
       *[other] { $n } секунды
    }
ui-container-duration-minute =
    { $n ->
        [one] { $n } минута
        [few] { $n } минуты
        [many] { $n } минут
       *[other] { $n } минуты
    }
ui-container-duration-hour =
    { $n ->
        [one] { $n } час
        [few] { $n } часа
        [many] { $n } часов
       *[other] { $n } часа
    }
ui-container-duration-day =
    { $n ->
        [one] { $n } день
        [few] { $n } дня
        [many] { $n } дней
       *[other] { $n } дня
    }
ui-container-duration-week =
    { $n ->
        [one] { $n } неделя
        [few] { $n } недели
        [many] { $n } недель
       *[other] { $n } недели
    }
ui-container-duration-month =
    { $n ->
        [one] { $n } месяц
        [few] { $n } месяца
        [many] { $n } месяцев
       *[other] { $n } месяца
    }
ui-container-duration-year =
    { $n ->
        [one] { $n } год
        [few] { $n } года
        [many] { $n } лет
       *[other] { $n } года
    }

plugin-confirm-title-install = Установка { $name }
plugin-confirm-title-reinstall = Переустановка { $name }
plugin-confirm-title-update = Обновление { $name }
plugin-confirm-install = Установить
plugin-confirm-reinstall = Переустановить
plugin-confirm-update = Обновить
plugin-confirm-counting = { $action } ({ $seconds })
plugin-confirm-wait = Подтвердить можно через { $seconds } с
plugin-confirm-no-scripts = Не содержит сценариев
plugin-confirm-version = Версия
plugin-confirm-author = Автор
plugin-confirm-source = Источник
plugin-confirm-file = Файл
plugin-confirm-official = Официальный
plugin-confirm-local = Локальный файл
plugin-confirm-warn-local = Из локального файла, не проверен Rokan, на свой риск
plugin-confirm-warn-local-detail = Автор, разрешения и описания указаны самим плагином. Rokan их не проверял.
plugin-confirm-warn-root = Содержит сценарии, которые выполняются от имени root
plugin-confirm-warn-root-detail = Сценарии выполняются на выбранных хостах, и Rokan не ограничивает их действия.
plugin-confirm-will-install = Этот плагин будет
plugin-confirm-will-update = Это обновление будет
plugin-confirm-packages = Устанавливать системные пакеты
plugin-confirm-services = Включать и запускать службы
plugin-confirm-network = Загружать данные из сети
plugin-confirm-docker = Использовать Docker
plugin-confirm-system-files = Изменять системные файлы конфигурации
plugin-confirm-users = Создавать системных пользователей
plugin-confirm-scheduled = Добавлять задания по расписанию
plugin-confirm-declared = указано плагином
plugin-confirm-files-title = Файлы { $name } { $version }
plugin-confirm-files-footer = Только для чтения. Содержимое совпадает с файлами, которые будут загружены и выполнены.
plugin-confirm-files-compared = По сравнению с { $version }: изменено { $n }
plugin-confirm-files-unknown = нельзя сравнить { $n }
plugin-confirm-files-gone = удалено { $n }
plugin-confirm-files-differ = Содержимое пакета изменилось, но сравнить его по файлам нельзя
plugin-confirm-role-server = Выполняется на хосте от имени root: установка, обновление, удаление, чтение данных страницы, выполнение действий
plugin-confirm-role-module = Выполняется на хосте от имени root, когда его загружает сценарий
plugin-confirm-role-ui = Выполняется на этом компьютере без доступа к сети, файлам и учётным данным; в этой версии не используется
plugin-confirm-role-ui-loaded = Выполняется на этом компьютере без доступа к сети, файлам и учётным данным; в этой версии не используется. Если его загружает сценарий, выполняется на хосте от имени root
plugin-confirm-role-manifest = Манифест: системные пакеты, службы, порты и страница
plugin-confirm-role-icon = Значок
plugin-confirm-role-other = Другой файл; сценарии могут его читать и выполнять
plugin-confirm-file-new = Новый
plugin-confirm-file-changed = Изменён
plugin-confirm-file-same = Без изменений
plugin-confirm-file-unknown = Нельзя сравнить
plugin-confirm-binary = Не текстовый файл. Размер { $size }, SHA-256 { $sha256 }
plugin-confirm-ports-unread = Состояние межсетевого экрана пока неизвестно. Порты можно открыть на странице плагина после установки.
plugin-confirm-ports-none = На этом хосте нет межсетевого экрана, которым может управлять Rokan.
plugin-confirm-ports-off = Межсетевой экран отключён, открывать порты не нужно.
plugin-confirm-ports-read-only = Сейчас правила межсетевого экрана изменить нельзя. Порты можно открыть на странице плагина после установки.
plugin-confirm-port-open = Открыт
plugin-confirm-port-limited = Открыт для { $source }
plugin-confirm-install-on =
    { $n ->
        [one] Установить на { $n } хост
        [few] Установить на { $n } хоста
        [many] Установить на { $n } хостов
       *[other] Установить на { $n } хоста
    }
plugin-confirm-update-on =
    { $n ->
        [one] Обновить { $n } хост
        [few] Обновить { $n } хоста
        [many] Обновить { $n } хостов
       *[other] Обновить { $n } хоста
    }
plugin-confirm-repository = Добавлять источник пакетов
plugin-confirm-repository-key = ключ подписи входит в плагин
plugin-confirm-new-key = Заменять ключ источника
plugin-confirm-new-key-hosts = хосты с официальным источником
plugin-confirm-theme = Добавлять цветовые темы
plugin-confirm-command = Добавлять быструю команду
plugin-confirm-script = Выполнять сценарий
plugin-confirm-role-key = Открытый ключ источника пакетов
plugin-confirm-role-theme = Цветовая тема
plugin-confirm-files-offered = Только для чтения. Содержимое совпадает с пакетом, который предлагает Rokan.

plugin-list-checking = Проверка
plugin-list-not-installed = Не установлен
plugin-list-installed = Установлен
plugin-list-available = Можно обновить до { $version }
plugin-list-unsupported = Не поддерживается на этом хосте
plugin-list-needs-managers = Нужен { $managers }
plugin-list-needs-docker = Нужны Docker и Docker Compose
plugin-list-needs-systemd = Нужен systemd
plugin-list-or-two = { $a } или { $b }
plugin-list-or-three = { $a }, { $b } или { $c }
plugin-list-installing = Установка
plugin-list-updating = Обновление до { $version }
plugin-list-uninstalling = Удаление
plugin-list-install-failed = Установка не удалась
plugin-list-update-failed = Обновление не удалось
plugin-list-uninstall-failed = Удаление не удалось
plugin-list-still-using = По-прежнему используется { $version }
plugin-list-damaged = Повреждён
plugin-list-damaged-note = Не удаётся прочитать запись об установке
plugin-list-newer-rokan = Нужна более новая версия Rokan
plugin-list-version = Версия плагина { $version }
plugin-list-version-unknown = Версия плагина неизвестна
plugin-list-files = Просмотреть файлы плагина
plugin-list-uninstall = Удалить
plugin-list-force-remove = Удалить принудительно
plugin-choice-official = { $version } · официальный источник
plugin-choice-system = Из системы
plugin-list-update = Есть обновление
plugin-error-step-prepare = Подготовка
plugin-error-step-repository = Добавление источника пакетов
plugin-error-step-packages = Установка системных пакетов
plugin-error-step-packages-check = Проверка системных пакетов
plugin-error-step-install = Выполнение сценария установки
plugin-error-step-services = Запуск служб
plugin-error-step-update = Выполнение сценария обновления
plugin-error-step-switch = Переключение версии
plugin-error-step-stop = Остановка служб
plugin-error-step-uninstall = Выполнение сценария удаления
plugin-error-step-remove-packages = Удаление системных пакетов
plugin-error-step-remove = Удаление плагина
plugin-error-step-action = Выполнение действия
plugin-error-failed =
    { $task ->
        [install] Установка не удалась: { $reason }
        [update] Обновление до { $version } не удалось: { $reason }
        [uninstall] Удаление не удалось: { $reason }
       *[action] Действие не выполнено: { $reason }
    }
plugin-error-see-output =
    { $task ->
        [install] Установка не удалась. Проверьте вывод.
        [update] Обновление до { $version } не удалось. Проверьте вывод.
        [uninstall] Удаление не удалось. Проверьте вывод.
       *[action] Действие не выполнено. Проверьте вывод.
    }
plugin-error-cancelled =
    { $task ->
        [install] Установка отменена.
        [update] Обновление отменено.
        [uninstall] Удаление отменено.
       *[action] Действие отменено.
    }
plugin-error-interrupted =
    { $task ->
        [install] Установка прервана.
        [update] Обновление до { $version } не удалось: задание прервано.
        [uninstall] Удаление прервано.
       *[action] Действие прервано.
    }
plugin-error-interrupted-detail = Агент был остановлен или перезапущен.
plugin-error-retry-from = Повтор продолжит с шага «{ $step }».
plugin-error-cancelled-detail = Остановлено на шаге «{ $step }». Установленные системные пакеты остались на хосте.
plugin-error-update-detail = Остановлено на шаге «{ $step }». { $version } можно использовать, но система может находиться между старой и новой версией.
plugin-error-uninstall-detail = Данные и действия на странице плагина больше недоступны. При повторе сохраняется выбор, сделанный при удалении.
plugin-error-upgrade = Сначала нужно обновить всю систему.
plugin-error-upgrade-detail = На этом хосте есть пакеты, ожидающие обновления, а pacman не поддерживает частичное обновление.
plugin-error-start = Не удалось запустить { $unit }.
plugin-error-stop = Не удалось остановить { $unit }.
plugin-error-script-failed = Сценарий сообщил об ошибке.
plugin-error-script-faulty = Ошибка в сценарии плагина.
plugin-error-script-author = Передайте вывод автору плагина.
plugin-error-timeout = Сценарий выполнялся более 30 минут и был остановлен.
plugin-error-timeout-short = Сценарий выполнялся более 30 секунд и был остановлен.
plugin-error-stopped = Отменено, или агент был остановлен.
plugin-error-system = Операция на хосте завершилась ошибкой.
plugin-error-source = Не удалось использовать официальный источник. Проверьте вывод.
plugin-error-official = Идентификатор «{ $id }» принадлежит официальному плагину. Локальный файл не может заменить официальный плагин.
plugin-error-older = Установлен { $name } { $installed }, а версия этого файла — { $version }. Установить более низкую версию нельзя.
plugin-error-package = Этот файл не является пакетом плагина.
plugin-error-needs-managers = Этому плагину нужен { $managers }.
plugin-error-needs-docker = Нужно установить Docker и Docker Compose.
plugin-error-needs-agent = Этому плагину нужен агент { $version } или новее. Обновите Rokan, вместе с ним обновится и агент на хосте.
plugin-error-needs-systemd = Этому плагину нужен systemd.
plugin-error-refused-release = В официальном источнике нет этой версии для системы этого хоста.
plugin-error-refused-installed = Уже установлен { $name } { $version }, это не выбранная версия.
plugin-error-refused-repository = Этот источник пакетов уже настроен в { $path }.
plugin-error-refused-kept = Файл { $path } остался от прежней установки. Выберите версию, которая была установлена тогда.
plugin-error-scripts = Плагин содержит сценарии, но их выполнение от имени root не подтверждено.
plugin-error-state =
    { $state ->
        [installing] { $name } устанавливается с другого устройства. Обновите список и повторите попытку.
        [updating] { $name } обновляется с другого устройства. Обновите список и повторите попытку.
        [uninstalling] { $name } удаляется с другого устройства. Обновите список и повторите попытку.
        [install_failed] Установка { $name } не удалась, поэтому действие невозможно. Обновите список и повторите попытку.
        [update_failed] Обновление { $name } не удалось, поэтому действие невозможно. Обновите список и повторите попытку.
        [uninstall_failed] Удаление { $name } не удалось, поэтому действие невозможно. Обновите список и повторите попытку.
        [damaged] Запись об установке { $name } повреждена, поэтому действие невозможно. Обновите список и повторите попытку.
       *[installed] { $name } уже установлен. Обновите список и повторите попытку.
    }

plugin-page-started = Запущена
plugin-page-oneshot = Без постоянного процесса
plugin-page-not-found = Не найдена
plugin-page-names-unread = Не удалось прочитать часть записей.
plugin-page-names-invalid = Записи с недопустимым или повторяющимся именем не показаны.
plugin-page-truncated = Результат сокращён: не более { $rows } строк и { $bytes } байт на значение.
plugin-page-row-chars = Имя содержит неподдерживаемые символы, действия здесь недоступны
plugin-page-row-name = Имя отсутствует, слишком длинное или повторяется, действия здесь недоступны
plugin-page-port-closed = Не открыт
plugin-page-port-unknown = Не удаётся определить
plugin-page-port-off = Межсетевой экран выключен
plugin-page-port-none = Нет межсетевого экрана, которым может управлять Rokan
plugin-page-open = Открыть
plugin-page-open-port = Открыть { $port }
plugin-page-rules-locked = Сейчас нельзя изменить правила межсетевого экрана.
plugin-page-unread = Сначала нужно прочитать текущие данные.
plugin-page-log-unavailable = В журналах можно просматривать только несжатые файлы из /var/log и его папок первого уровня.
plugin-page-row-title = { $action } «{ $row }»
plugin-page-row-question = { $action } «{ $row }»?
plugin-page-rule-chars = Допустимы только { $chars }
plugin-page-rule-and = { $a } и { $b }
plugin-page-rule-space = пробел
plugin-page-rule-min = Не менее { $n } символов
plugin-page-rule-max = Не более { $n } символов
plugin-page-rule-length = От { $min } до { $max } символов
plugin-page-rule-optional = Можно оставить пустым
plugin-page-rule-empty = Не может быть пустым
plugin-page-rule-control = Не может содержать управляющие символы
plugin-page-rule-number = Целое число от { $min } до { $max }
plugin-page-rule-choice = Нужно выбрать вариант
plugin-task-running =
    { $task ->
        [install] Установка { $name }…
        [update] Обновление { $name }…
        [uninstall] Удаление { $name }…
       *[action] Выполняется «{ $name }»…
    }
plugin-task-done =
    { $task ->
        [install] Плагин { $name } установлен.
        [update] Плагин { $name } обновлён до { $version }.
        [uninstall] Плагин { $name } удалён.
       *[action] Действие «{ $name }» выполнено.
    }
plugin-task-leave =
    { $task ->
        [install] Установка продолжится на хосте, даже если закрыть эту страницу или отключиться.
        [update] Обновление продолжится на хосте, даже если закрыть эту страницу или отключиться.
        [uninstall] Удаление продолжится на хосте, даже если закрыть эту страницу или отключиться.
       *[action] Действие продолжится на хосте, даже если закрыть эту страницу или отключиться.
    }
plugin-task-leave-closed = { $leave } { $reason }.
plugin-task-closed-packages = Пока работает менеджер пакетов, отмена невозможна
plugin-task-closed-switch = Во время переключения версий отмена невозможна
plugin-task-closed-remove = Во время удаления плагина отмена невозможна
plugin-task-cancelling = Отмена
plugin-task-lost = Вывод задачи прерван.
plugin-task-lost-detail = Возможно, задача ещё выполняется на хосте. Обновите, чтобы прочитать её снова.
plugin-task-steps = Шаги
plugin-task-steps-retry = При повторе будут выполнены
plugin-task-remove-data = Данные плагина также будут удалены
plugin-task-busy = Выполняется задача плагина { $name }
plugin-task-cancel = Отмена задачи плагина
plugin-task-label-install = Установка плагина
plugin-task-label-update = Обновление плагина
plugin-task-label-uninstall = Удаление плагина
plugin-task-label-action = Действие плагина
plugin-refused = Агент отклонил эту операцию с плагином
plugin-list-from-file = Установить из файла
plugin-notice-damaged = Запись об установке { $name } повреждена
plugin-notice-damaged-detail = Не удаётся прочитать состояние или файлы этого плагина на хосте, поэтому его нельзя использовать, повторить или обновить. После удаления регистрации плагин можно установить снова. { $name } и его данные не затрагиваются.
plugin-notice-newer = Для { $name } нужна более новая версия Rokan
plugin-notice-newer-detail = Этот плагин установлен более новой версией Rokan, и эта версия не может его прочитать. Обновите Rokan, чтобы продолжить работу с ним, или удалите его.
plugin-confirm-files-installed = Только для чтения. Содержимое совпадает с версией, установленной на хосте.
plugin-uninstall-title = Удалить { $name }?
plugin-uninstall-message = Плагин и его страница будут удалены с хоста «{ $host }». Перечисленное ниже выполняется, только если отмечено.
plugin-uninstall-services = Остановить и отключить службы
plugin-uninstall-services-detail = { $units }. Приложения, использующие эти службы, не смогут подключиться.
plugin-uninstall-packages = Удалить системные пакеты
plugin-uninstall-packages-detail = { $packages }. Другие пакеты, установленные вместе с ними, и файлы конфигурации сохраняются.
plugin-uninstall-data = Удалить данные плагина
plugin-uninstall-data-detail = Файлы, сохранённые плагином в каталоге данных агента. После удаления восстановить их невозможно.
plugin-uninstall-with-data = Удалить вместе с данными
plugin-force-title = Принудительно удалить { $name }?
plugin-force-message = Удаляются только запись о плагине и его страница. Скрипт удаления не запускается, службы не останавливаются, системные пакеты не удаляются. Установленное плагином может остаться на хосте и больше не управляется из Rokan.
plugin-force-with-data = Принудительно удалить вместе с данными
plugin-dialog-file = Этот файл нельзя установить
plugin-dialog-unreadable = Не удалось прочитать выбранный файл.
plugin-dialog-unsupported = Этот хост не поддерживает { $name }
plugin-dialog-busy-detail = Повторите попытку после завершения текущей операции. Изменения не внесены.
plugin-dialog-changed = Состояние плагина изменилось
plugin-dialog-changed-detail = Плагин { $name } изменён с другого устройства. Обновите данные и повторите попытку.
plugin-dialog-failed =
    { $task ->
        [install] Не удалось установить { $name }
        [update] Не удалось обновить { $name }
       *[uninstall] Не удалось удалить { $name }
    }
plugin-dialog-upload = Не удалось передать пакет плагина на хост «{ $host }». Изменения не внесены.

agent-uninstall-plugins = Программы плагинов { $names } останутся на хосте. Rokan перестанет управлять ими и удалит данные плагинов из каталога Rokan.
agent-uninstall-plugins-unknown = Не удалось прочитать список плагинов. Установленные программы останутся без управления, а данные плагинов из каталога Rokan будут удалены.

plugin-confirm-id = ID плагина
plugin-confirm-replaces = Заменит установленный плагин «{ $name }» ({ $author })
plugin-confirm-new-services = Новые службы

plugin-page-gone = Плагин или строка изменились. Форма закрыта.
plugin-page-unknown = Результат неизвестен. Перед повтором проверьте текущее состояние.
plugin-port-moved = Порт { $port } не открыт. Служба теперь использует { $current }.
plugin-port-stopped = Автоматическое открытие остановлено. Проверьте порты в межсетевом экране: { $ports }.
plugin-port-note = Изменение касается только межсетевого экрана и не затрагивает плагин.
plugin-home-host = Хост
plugin-home-local = Этот компьютер
plugin-home-hosts =
    { $n ->
        [one] { $n } хост
        [few] { $n } хоста
        [many] { $n } хостов
       *[other] { $n } хоста
    }
plugin-home-progress = { $task } · { $done } из { $total }
plugin-home-failed = Ошибок: { $n }
plugin-home-updating = Обновление
plugin-home-removing = Удаление
plugin-home-uploading = Передача пакета
plugin-home-install-on = Установить на хосты
plugin-home-offline =
    { $n ->
        [one] Ещё { $n } хост не подключён и не показан
        [few] Ещё { $n } хоста не подключены и не показаны
        [many] Ещё { $n } хостов не подключены и не показаны
       *[other] Ещё { $n } хоста не подключены и не показаны
    }
plugin-home-unread = Не удалось прочитать плагины на { $names }, они не показаны
plugin-home-when-official = при выборе официального источника
plugin-home-services = Управлять службами
plugin-home-ports = Использовать порты
plugin-home-root = Выполнять сценарии от root
plugin-home-here = На этом компьютере
plugin-home-run-code = Выполняет код
plugin-home-use-network = Использует сеть
plugin-home-yes = Да
plugin-home-no = Нет
plugin-home-supports = Поддерживает
plugin-home-checked = Каталог плагинов проверен: { $time }
plugin-home-check-failed = Не удалось обновить каталог плагинов.
plugin-home-check-shown = Показан каталог от { $time }.
plugin-home-check-embedded = Показаны плагины, поставляемые с Rokan.
plugin-home-empty = Нет плагинов
plugin-home-no-match = Нет подходящих плагинов
plugin-target-install = Установить на
plugin-target-update = Обновить
plugin-target-count = Выбрано: { $n }
plugin-target-offline = Не подключён
plugin-target-no-agent = Агент не установлен
plugin-target-old-agent = Требуется обновление агента
plugin-target-busy = Занят
plugin-target-unread = Не удалось прочитать
plugin-target-no-source = Нет официального источника
plugin-target-no-version = В официальном источнике нет { $version }
plugin-target-has = Уже есть { $name } { $version }
plugin-target-repository = Источник пакетов уже есть
plugin-target-keep = Выберите { $version }
plugin-target-keep-any = Выберите прежнюю версию
plugin-version-label = Версия { $name }
plugin-version-hint = После установки основную версию изменить нельзя. Дополнительные версии обновляются вместе с системой.
plugin-remove = Удалить
plugin-remove-title = Удалить { $name }?
plugin-remove-message = В разделе «Внешний вид» используется тема { $theme } из этого плагина. После удаления будет использоваться тема по умолчанию.

plugin-view-section = Плагины
plugin-view-more = Другие действия
plugin-view-name = Название
plugin-view-summary = Описание
plugin-view-source = Источник
plugin-view-version = Версия плагина
plugin-view-status = Состояние
plugin-view-services = Службы
plugin-view-unit = Юнит
plugin-view-description = Описание
plugin-view-ports = Порты
plugin-view-use = Назначение
plugin-view-current = Используется
plugin-view-firewall = Межсетевой экран
plugin-view-in-firewall = Открыть в межсетевом экране
plugin-view-logs = Журналы
plugin-view-in-logs = Открыть в журналах
plugin-view-read-at = Прочитано в { $time }
plugin-view-reading = Чтение…
plugin-view-unreadable = Не удалось прочитать.
plugin-view-empty = Нет записей
plugin-view-choose = Не выбрано
plugin-view-refused = Хост не выполнил это действие:
plugin-view-output = Вывод
plugin-view-output-hide = Скрыть вывод
plugin-view-files = Файлы
plugin-view-file = Просмотр
plugin-view-open-port = Открыть в межсетевом экране после установки
plugin-view-ready = Теперь можно подтвердить
plugin-view-start = Запустить
plugin-view-stop = Остановить…
plugin-view-restart = Перезапустить…

ui-route-open = Проверка маршрута…
ui-route-title = Проверка маршрута
ui-route-start = Начальная точка
ui-route-end = Конечная точка
ui-route-method = Способ
ui-route-swap = Поменять точки местами
ui-route-type-address = Ввести адрес…
ui-route-address-placeholder = IP-адрес или доменное имя
ui-route-use-tcp = Использовать TCP
ui-route-update-agent = Обновить агент
ui-route-download = Скачать
ui-route-restart = Начать заново
route-out = Туда
route-back = Обратно
route-column-hop = Узел
route-column-address = Адрес
route-column-loss = Потери
route-column-average = Сред., мс
route-column-min = Мин., мс
route-column-max = Макс., мс
route-column-jitter = Джиттер, мс
route-no-answer = Нет ответа
route-answers = { $address }  ответов: { $n }
route-running = Выполняется · { $time }
route-stopped = Остановлен · { $time }
route-hops = Узлов: { $n }
route-loss = Потери { $loss }%
route-port-closed = Порт закрыт
route-end-silent = Конечная точка не отвечает
route-end-missed = Конечная точка не достигнута
route-busy = Хост занят другими тестами
route-lost = { $host }: соединение потеряно
route-lost-kept = { $host }: соединение потеряно · Показаны последние результаты
route-fault-resolve = Не удалось определить адрес { $target }
route-fault-address = { $target } не является адресом отдельного хоста
route-fault-network = Не удалось отправить пакеты на { $target }. Нет сети или маршрута к этому адресу
route-fault-denied = Система не разрешает тесты по ICMP
route-fault-denied-icmp = Система не разрешает тесты по ICMP. Попробуйте TCP
route-fault-denied-tcp = Система не разрешает тесты по TCP. Попробуйте ICMP
route-same = Начальная и конечная точки совпадают
route-not-host = Конечная точка не является подключённым хостом. Обратный маршрут недоступен
route-no-address = Публичный адрес этого компьютера неизвестен. Тест невозможен
route-back-offline = Для обратного маршрута подключитесь к { $host }
route-offline = { $host }: нет подключения
route-needs-agent = { $host }: агент не установлен
route-needs-update = { $host }: требуется обновление агента
route-agent-pending = { $host }: агент не готов
route-unsupported = { $host }: агент не поддерживается
route-missing = Тест маршрута с хоста выполняет агент. Если начальная точка — этот компьютер, агент не нужен.
route-hint-placeholder = Имя указывает на { $address } — служебный адрес прокси-программы. Результаты ниже не отражают реальный маршрут.
route-hint-intercepted = Прокси в локальной сети перехватил соединение с этим адресом. Результаты ниже не отражают реальный маршрут.
route-hint-jump-start = Подключение к хосту идёт через промежуточный хост { $host }. Он выбран начальной точкой.
route-hint-jump-direct = Подключение к хосту идёт через промежуточный хост { $host }. Ниже показан прямой маршрут с этого компьютера, а не реальный путь соединения.
route-hint-bench = На { $host } идёт тест производительности. Задержка и потери будут завышены.
route-hint-bench-local = На этом компьютере идёт тест производительности. Задержка и потери будут завышены.
route-hint-proxy = Подключение к хосту идёт через прокси. Ниже показан маршрут без прокси.
route-hint-end-jump =
    { $side ->
        [back] Обратный маршрут ведёт к адресу промежуточного хоста { $host }, а не к этому компьютеру.
       *[out] Маршрут ведёт к адресу промежуточного хоста { $host }, а не к этому компьютеру.
    }
route-hint-end-proxy =
    { $side ->
        [back] Обратный маршрут ведёт к адресу прокси, а не к этому компьютеру.
       *[out] Маршрут ведёт к адресу прокси, а не к этому компьютеру.
    }
route-hint-silent = Конечная точка не отвечает на ICMP. Возможно, ping на хосте запрещён.
route-hint-loss = Потери начинаются с узла { $hop } и продолжаются до конечной точки.
route-hint-far = Проверено до узла { $hop }, конечная точка не достигнута.
route-hint-cut = После узла { $hop } ответов нет. Маршрут обрывается здесь, либо дальнейшие маршрутизаторы и хост не отвечают.
route-hint-cut-all = На маршруте нет ни одного ответа. Он обрывается рядом с начальной точкой, либо маршрутизаторы и хост не отвечают.
route-hint-blocked = Узел { $hop } сообщил, что конечная точка недоступна. Маршрут обрывается здесь.
route-hint-limited = На узле { $hop } есть потери, а в конечной точке их нет. Обычно маршрутизатор ограничивает ответы, на соединение это не влияет.
route-copy-note = Может содержать публичный адрес этого компьютера
route-column-network = Сеть
route-network-lan = Локальная сеть
route-network-carrier = Сеть оператора
route-networks-missing = Названия сетей не загружены · 5,3 МБ, источник DB-IP
route-networks-downloading = Загрузка названий сетей · { $percent }%
route-networks-unreachable = Не удалось загрузить названия сетей: нет соединения с download.db-ip.com
route-networks-unusable = Не удалось загрузить названия сетей: файл непригоден
route-networks-unsaved = Не удалось загрузить названия сетей: файл не сохранён
route-networks-ready =
    Названия сетей от DB-IP · { $month ->
        [1] январь
        [2] февраль
        [3] март
        [4] апрель
        [5] май
        [6] июнь
        [7] июль
        [8] август
        [9] сентябрь
        [10] октябрь
        [11] ноябрь
       *[12] декабрь
    } { $year }

latency-empty = Агент на этом хосте постоянно измеряет задержку, джиттер и потери до целей.
latency-needs-agent = Мониторинг задержки выполняет агент.
latency-needs-update = Эта версия агента устарела и не поддерживает мониторинг задержки.
latency-add = Добавить цель…
latency-full = Достигнут предел числа целей ({ $max })
latency-target = Цель
latency-last-hour = Последний час
latency-loss = Потери
latency-delay = Задержка
latency-range-hour = 1 час
latency-range-day = 24 часа
latency-range-week = 7 дней
latency-range-quarter = 90 дней
latency-average = Среднее
latency-min = Минимум
latency-max = Максимум
latency-jitter = Джиттер
latency-moved = Адрес { $name } изменён на { $new }, но отслеживается по-прежнему { $old }. Чтобы обновить его, измените и сохраните цель.
latency-alert-loss = Потери от { $name } до { $target } превышают { $limit }% уже 5 минут
latency-alert-delay = Задержка от { $name } до { $target } превышает { $limit } мс уже 5 минут
activity-latency-loss-raised = Потери от { $name } до { $target } превысили порог
activity-latency-loss-cleared = Потери от { $name } до { $target } вернулись в норму
activity-latency-delay-raised = Задержка от { $name } до { $target } превысила порог
activity-latency-delay-cleared = Задержка от { $name } до { $target } вернулась в норму
latency-form-add = Добавить цель
ui-latency-edit = Изменить…
latency-form-edit = Изменить цель
latency-form-start = Начало: { $name }
latency-form-choose = Выберите хост или введите адрес
latency-form-type = Ввести адрес
latency-form-type-open = Ввести адрес…
latency-form-address = Адрес
latency-form-name = Имя
latency-form-optional = Необязательно
latency-form-method = Способ
latency-form-port = Порт
latency-form-alerts = Оповещения
latency-form-loss = Потери выше
latency-form-delay = Задержка выше
latency-form-note = Оповещение приходит через 5 минут и только пока Rokan подключён к { $name }.
latency-form-ssh = Порт { $port } — это порт SSH хоста { $name }. Каждая проверка (раз в 15 секунд) оставляет запись в его журнале SSH.
latency-form-address-changed = Адрес изменён. После сохранения история начнётся заново, а прежняя будет удалена.
latency-form-method-changed = Способ изменён. После сохранения история начнётся заново, а прежняя будет удалена.
latency-form-port-changed = Порт изменён. После сохранения история начнётся заново, а прежняя будет удалена.
latency-form-invalid-address = Введите действительный IP-адрес или имя хоста
latency-form-invalid-loss = Потери должны быть от 1 до 100
latency-form-invalid-delay = Введите задержку
latency-form-duplicate = Эта цель уже отслеживается
latency-conflict = Цели изменены в другом месте. Это изменение не сохранено.
latency-delete-title = Удалить цель { $name }?
latency-delete-text = Мониторинг будет остановлен, а вся история этой цели удалена. Это действие нельзя отменить.
latency-matrix-note = Средняя задержка за последний час · строка — начало, столбец — конец
latency-matrix-hidden = Не показано: { $count } · не подключены и не отслеживаются
latency-matrix-start = Начало
latency-matrix-loss = Потери { $value }
latency-matrix-add = Добавить
latency-matrix-offline = Не подключён. Данные, измеренные с этого хоста, недоступны.
latency-matrix-no-agent = Без агента этот хост не может быть началом
latency-matrix-empty = Ничего не отслеживается.
latency-matrix-empty-hint = Добавляйте цели в ячейках или выберите несколько хостов в списке и включите взаимный мониторинг.
latency-cell-hour = Среднее за последний час
latency-cell-day = Последние 24 часа
latency-mutual-title = Включить взаимный мониторинг задержки (хостов: { $count })?
latency-mutual-summary = Направлений: { $all }. Новых: { $new } · имеющихся: { $old }.
latency-mutual-summary-skipped = Направлений: { $all }. Новых: { $new } · имеющихся: { $old } · пропущено: { $skipped }.
latency-mutual-note = На каждом начальном хосте сохраняются адреса остальных. Новые цели используют ICMP и оповещают при потерях выше { $limit }%.
latency-mutual-new = Новое
latency-mutual-present = Имеется
latency-mutual-skipped = Пропущено
latency-mutual-failed = Ошибка
latency-mutual-no-agent = На { $name } не установлен агент, поэтому он не может быть началом.
latency-mutual-old-agent = Агент на { $name } устарел, поэтому он не может быть началом.
latency-mutual-offline = { $name } не подключён, поэтому не может быть началом.
latency-mutual-full = На { $name } достигнут предел числа целей ({ $max }).
latency-mutual-failure = { $name }: { $reason }
latency-mutual-reading = Чтение отслеживаемых целей…
latency-mutual-done = Добавлено целей: { $count }
latency-source-local = От этого компьютера до этого хоста
latency-source-targets = Отслеживаемые цели
ui-host-action-monitor-latency = Взаимный мониторинг задержки…

tunnel-target-self = Порт этого хоста
tunnel-target-address = Другой адрес
tunnel-target-host = Другой хост
tunnel-label-port = Порт на { $name }
tunnel-label-service = Служба на { $name }
tunnel-label-service-unknown = Служба на целевом хосте
tunnel-label-via = Через
tunnel-label-transport = Транспорт
tunnel-label-way = Направление подключения
tunnel-no-agent = Агент не установлен
tunnel-connect-hint = Службу можно выбрать после подключения
tunnel-not-linux = { $host } — не хост Linux, туннель не поддерживается
tunnel-reading = Чтение состояния хостов…
tunnel-all-addresses = Все адреса
tunnel-via-tls = Прямое TLS
tunnel-via-tls-note = Передаёт агент, пакеты устанавливать не нужно. Доступны и службы, которые слушают только 127.0.0.1.
tunnel-via-wireguard-note = Передаёт ядро системы, нужен пакет wireguard-tools. Служба должна слушать все адреса.
tunnel-via-plain = Без шифрования
tunnel-via-plain-note = Без туннеля, напрямую на публичный адрес целевого хоста. Служба должна слушать этот адрес.
tunnel-plain-refused = Недоступно: { $reason }
tunnel-plain-bound = { $service } слушает только { $address }, а должна слушать публичный адрес
tunnel-wireguard-bound = { $service } слушает только { $address }, а должна слушать все адреса
tunnel-wireguard-kernel = Ядро { $name } не поддерживает WireGuard
tunnel-wireguard-foreign = Интерфейс rokan0 на { $name } не управляется Rokan
tunnel-wireguard-lost = Ключ WireGuard на { $name } отсутствует или повреждён
tunnel-wireguard-installer = На { $name } нет wireguard-tools, а также apt, dnf и pacman
tunnel-wireguard-addresses = В диапазоне 10.86.0.0–10.95.255.255 нет свободного адреса туннеля
tunnel-wireguard-network = Сеть { $network } на { $name } содержит адрес туннеля { $address }
tunnel-plain-ipv6 = ufw не поддерживает проброс на адрес IPv6
tunnel-plain-note = Шифруются ли данные между хостами, зависит от самой службы. Межсетевой экран { $name } должен разрешать { $port } с адреса { $source }.
tunnel-plain-note-any = Шифруются ли данные между хостами, зависит от самой службы. Межсетевой экран { $name } должен разрешать { $port }.
tunnel-installs-both = На оба хоста будет установлен пакет wireguard-tools.
tunnel-installs-one = На { $name } будет установлен пакет wireguard-tools.
tunnel-notes = { $first } { $then }
tunnel-udp-quic = Для UDP нужен QUIC
tunnel-udp-over-tcp = Туннель между хостами использует TCP и не передаёт UDP.
tunnel-standing = Между { $entry } и { $target } уже есть туннель.
tunnel-way = { $from } подключается к { $to }
tunnel-way-auto = Автоматически: { $way }
tunnel-no-public = У { $name } нет публичного адреса
tunnel-behind-jump = { $name } подключён через промежуточный хост или прокси
tunnel-unresolved = { $from } не может определить адрес { $name }
tunnel-same-host = Это тот же хост, что и вход.
tunnel-source-invalid = Недопустимый адрес или сеть
tunnel-port-forwarded = Используется другим пробросом портов
tunnel-page-gone = Страница межсетевого экрана этого хоста не готова. Обновите её и повторите попытку.
tunnel-side-entry = { $name } — вход
tunnel-side-target = { $name } — целевой хост
tunnel-term-open = Открыть порт
tunnel-term-dial = Подключается к
tunnel-term-allow = Разрешить доступ
tunnel-term-interface = Новый интерфейс
tunnel-only = только { $name }
tunnel-service-note = Предоставляется агентом, работает от обычного пользователя
tunnel-source-translated = Исходящий адрес { $name } определить нельзя, поэтому источник не ограничен. Подключения других хостов отклоняются.
tunnel-source-moving = Адрес { $name } непостоянен, поэтому источник не ограничен. Подключения других хостов отклоняются.
tunnel-confirm-footer = После применения подключение SSH проверяется, при неудаче изменение отменяется
tunnel-step-check = Проверка обоих хостов
tunnel-step-setup = Настройка { $name }
tunnel-step-wait = Ожидание туннеля
tunnel-step-undo = Отмена изменений
tunnel-port-open = { $port } уже открыт.
tunnel-port-proving = { $port } открыт, проверяется подключение SSH.
tunnel-port-proved = { $port } открыт, подключение SSH работает.
tunnel-countdown = Осталось { $seconds } с. Без подтверждения изменение будет отменено.
tunnel-service-started = Служба прямого TLS запущена.
tunnel-installing = Установка wireguard-tools на { $name }.
tunnel-install-failed = Не удалось установить wireguard-tools: { $reason }
tunnel-install-failed-on = Не удалось установить wireguard-tools на { $name }: { $reason }
tunnel-install-other = Менеджер пакетов сообщил об ошибке.
tunnel-slow = Прошло { $seconds } с, но { $from } не подключился к { $to }.
tunnel-slow-hint = Проверьте группу безопасности у провайдера { $name }. Нужно разрешить:
tunnel-keep-waiting = Продолжить ожидание
tunnel-cancel = Отменить и вернуть
talk-cancelled = Отменено
tunnel-failed = Не удалось добавить.
tunnel-failed-restored = Не удалось добавить. Оба хоста возвращены в прежнее состояние.
tunnel-reapplied = Перенаправление порта применено снова.
tunnel-done = Перенаправление порта добавлено.
tunnel-left = { $name } не восстановлен, осталось: { $what }.
talk-no-connection = Управляющее соединение с { $name } недоступно.
talk-timeout = Время операции на { $name } истекло.
tunnel-kept-unknown = Не удалось подтвердить, удалены ли настройки на { $name }.
tunnel-left-unknown = Не удалось подтвердить, восстановлен ли { $name }.
tunnel-left-used = На { $name } остаётся: { $what }. Это используют другие настройки.
tunnel-rule-asleep = Межсетевой экран на { $name } не запущен. Правило, разрешающее { $port }, сохранено и снова вступит в силу после его запуска.
tunnel-forward-asleep = Межсетевой экран на { $name } не запущен. Перенаправление порта { $port } сохранено и снова вступит в силу после его запуска.
tunnel-left-rule = правило межсетевого экрана { $port }
tunnel-left-forward = проброс порта { $port }
tunnel-left-tunnel = туннель к { $name }
tunnel-changed = Состояние хостов изменилось, операция остановлена.
talk-lost = Подключение к { $name } потеряно и не восстановилось за 30 секунд.
tunnel-reverted = После изменения межсетевого экрана не удалось установить новое подключение SSH к { $name }. Изменение отменено.
talk-busy = Агент на { $name } занят другим изменением.
tunnel-not-applied = Не удалось изменить туннель на { $name }.
tunnel-relaunch = Изменяется перенаправление порта между двумя хостами. Перезапуск прервёт изменение.
tray-tunnels-count = изменяемых перенаправлений портов: { $n }
tunnel-label-active = Текущие соединения
tunnel-label-received = Получено
tunnel-label-sent = Отправлено
tunnel-label-entry = Вход
tunnel-label-exit = Целевая служба
tunnel-label-incoming = С других хостов
tunnel-label-last = Последнее соединение
tunnel-label-tunnel = Туннель
tunnel-label-tunnel-port = Порт туннеля
tunnel-from = С { $name }
tunnel-full = достигнут предел
tunnel-gone = На { $name } больше нет туннеля к этому хосту.
tunnel-gone-forward = На { $name } больше нет перенаправления на { $service }.
tunnel-idle = Туннель к { $name } не используется ни одним перенаправлением.
tunnel-remains = На этом хосте остались служба прямого TLS и правило, разрешающее { $port }.
tunnel-remains-service = На этом хосте осталась служба прямого TLS.
tunnel-remains-rule = На этом хосте соответствующий доступ всё ещё разрешён.
tunnel-remains-interface = На этом хосте остался интерфейс rokan0.
tunnel-remains-interface-port = На этом хосте остались интерфейс rokan0 и правило, разрешающее { $port }.
tunnel-differs = Настройки двух хостов различаются.
tunnel-differs-transport = { $entry } использует { $here }, { $target } использует { $there }.
tunnel-differs-both = И { $entry }, и { $target } настроены подключаться друг к другу.
tunnel-differs-neither = И { $entry }, и { $target } настроены ждать подключения друг друга.
tunnel-differs-missing = { $entry } перенаправляет на { $here }, но на { $target } нет соответствующей настройки.
tunnel-differs-service = { $entry } перенаправляет на { $here }, { $target } разрешает { $there }.
tunnel-differs-forward = В межсетевом экране { $name } нет перенаправления порта на { $target }.
tunnel-connecting = Туннель подключается.
tunnel-dropped = Туннель разорван в { $time }, идёт повторное подключение.
tunnel-dropped-note = До восстановления новые соединения с этим портом не будут устанавливаться.
tunnel-unreachable = Целевой хост недоступен.
tunnel-unreachable-in = С { $time } нет подключений от { $name }. Проверьте, что хост в сети и ему доступен { $port } на { $to }.
tunnel-unreachable-out = С { $time } не удаётся подключиться к { $to }. Проверьте, что хост в сети и его { $port } доступен с этого хоста.
tunnel-state-connecting = Подключение
tunnel-state-differs = Настройки различаются
tunnel-state-down = Туннель не запущен
tunnel-state-listen = Порт туннеля занят
tunnel-state-port = Порт занят
tunnel-state-refused = Соединение отклонено
tunnel-state-service = Служба не отвечает
tunnel-state-unknown = Состояние неизвестно
tunnel-state-unreachable = Целевой хост недоступен
tunnel-state-unreachable-entry = Входной хост недоступен
tunnel-silent = Служба туннеля на { $name } не отвечает.
tunnel-silent-note = Не удаётся прочитать состояние туннеля. Проверьте, запущена ли служба rokan-tunnel.
tunnel-down = Туннель не запущен.
tunnel-down-note = Интерфейс rokan0 на { $name } не запущен.
tunnel-absent-note = В интерфейсе rokan0 на { $name } нет этого туннеля.
tunnel-show-service = Показать службу
tunnel-no-service = Целевая служба не отвечает.
tunnel-no-service-note = { $place } на { $name } отклоняет соединения. Проверьте, запущена ли служба { $service }.
tunnel-no-service-unnamed = { $place } на { $name } отклоняет соединения. Проверьте, запущена ли служба.
tunnel-port-taken = { $port } на { $name } занят другой программой.
tunnel-port-taken-note = Перенаправление возобновится, когда порт освободится.
tunnel-state-deaf = Порт туннеля недоступен
tunnel-port-refused = Правило брандмауэра отклоняет { $port }: { $rule }. Сначала измените это правило.
tunnel-port-failed = { $name } не может прослушивать { $port }.
tunnel-listen-note = Этот хост сейчас не может принимать туннели. Попытки продолжаются автоматически.
tunnel-refused = Туннель от { $from } к { $to } отклонён.
tunnel-refused-note = Сохранённые на хостах ключи не совпадают. Удалите это перенаправление и добавьте снова.
tunnel-reapply = Повторно применить перенаправление порта
tunnel-reapply-button = Применить снова…
tunnel-reapply-now = Применить снова
tunnel-reapply-failed = Не удалось применить снова.
tunnel-reapply-restored = Не удалось применить снова. Оба хоста восстановлены.
tunnel-settled = Настройки хостов изменились, применять снова нечего.
tunnel-unchanged = Без изменений
tunnel-was = Было: { $value }
tunnel-delete = Удалить это перенаправление порта?
tunnel-delete-active = { $entry }:{ $port } больше не будет перенаправляться на { $target }. Будет разорвано соединений: { $count }.
tunnel-delete-idle = { $entry }:{ $port } больше не будет перенаправляться на { $target }.
tunnel-delete-exit = { $entry } больше не получит доступ к { $service } на { $target }.
tunnel-delete-offline = { $name } не подключён, поэтому его часть нельзя удалить сейчас. Настройки туннеля останутся там, их можно удалить при следующем подключении.
tunnel-delete-unread = Не удаётся прочитать настройки туннеля на { $name }, поэтому его часть нельзя удалить сейчас. Она останется, её можно удалить, когда чтение станет возможным.
tunnel-delete-reason = { $reason }. Сейчас можно удалить только часть на { $name }.
tunnel-delete-part = Удалить только часть на { $name }?
tunnel-delete-tunnel = Удалить туннель к { $name }?
tunnel-delete-too = Также удалить туннель к { $name }
tunnel-delete-here = Удалить эту часть
tunnel-delete-failed = Не удалось удалить.
tunnel-deleted = Перенаправление порта удалено.
tunnel-kept = На { $name } не удалось удалить: { $what }.
tunnel-step-delete = Удалить настройки с { $name }
tunnel-unused = Другие перенаправления не используют этот туннель. { $then }
tunnel-removes-both = Служба прямого TLS на обоих хостах и правило, разрешающее { $port }, также будут удалены.
tunnel-removes-services = Служба прямого TLS на обоих хостах также будет удалена.
tunnel-removes-here = Служба прямого TLS на { $name } и правило, разрешающее { $port }, также будут удалены.
tunnel-removes-service = Служба прямого TLS на { $name } также будет удалена.
tunnel-removes-shared = Служба прямого TLS и правила, нужные другим туннелям, останутся.
tunnel-removes-both-interfaces = Интерфейс rokan0 на обоих хостах и правило, разрешающее { $port }, также будут удалены.
tunnel-removes-interfaces = Интерфейс rokan0 на обоих хостах также будет удалён.
tunnel-removes-interface-here = Интерфейс rokan0 на { $name } и правило, разрешающее { $port }, также будут удалены.
tunnel-removes-interface = Интерфейс rokan0 на { $name } также будет удалён.
tunnel-removes-shared-interface = Интерфейс rokan0 и правила, нужные другим туннелям, останутся.
tunnel-others-reverted = Изменение брандмауэра на { $name } отменено вместе с другими изменениями, сделанными за это время.
agent-uninstall-forwards = Эти перенаправления портов прекратят работу
agent-uninstall-keeps = Эти перенаправления портов останутся
agent-uninstall-forwards-unknown = Не удалось прочитать список перенаправлений портов. Те, что идут через прямое TLS, прекратят работу.
agent-uninstall-ports = Межсетевой экран по-прежнему будет разрешать { $ports }. Ненужные правила следует удалить в нём вручную.
topology-entries = Вход: { $count }
topology-targets = Цель: { $count }
topology-unsaved = Не сохранён
topology-gone = Удалено на другом хосте
topology-offline = Не подключены: { $count }
topology-unread = Не удалось прочитать: { $count }
topology-hidden = их пробросы могут отсутствовать
topology-direction = Стрелки ведут от входа к цели
topology-idle = Без проброса
topology-empty = Между хостами нет проброса портов
topology-empty-hint = Перетащите точку справа от хоста на другой хост, чтобы добавить проброс портов.
topology-drag = Перетащите на другой хост, чтобы добавить проброс
topology-add = Добавить проброс: { $entry } → { $target }
topology-spoken = { $entry }: проброс на { $target }
topology-spoken-both = { $entry } и { $target }: взаимный проброс

ui-nav-costs = Расходы
ui-settings-costs = Расходы
ui-costs-reminder = Первое напоминание
ui-costs-reminder-hint =
    { $n ->
        [0] Напоминания не отправляются
        [3] Затем за 1 день и в день окончания срока
        [7] Затем за 1 день и в день окончания срока
       *[other] Затем за 7 дней, за 1 день и в день окончания срока
    }
ui-costs-lookup = Автоматически узнавать дату окончания
ui-costs-lookup-hint = Запрос в реестр каждые 7 дней, а незадолго до окончания срока — ежедневно. Домены передаются соответствующим реестрам, некоторые из них не шифруют запросы
ui-costs-currency = Пересчитывать в
ui-costs-currency-hint = По справочным курсам Европейского центрального банка, которые публикуются каждый рабочий день. Только для оценки
ui-costs-filter = Фильтр расходов
ui-costs-todo = Требуют действий
ui-costs-todo-count = Требуют действий: { $n }
ui-costs-add-host = Хост…
ui-costs-add-domains = Домены…
ui-costs-add-cost = Добавить расходы
ui-costs-first-host = Добавить хост
ui-costs-first-domain = Добавить домены
ui-costs-look-up = Запросить сейчас
ui-costs-look-up-all = Запросить даты окончания всех доменов
ui-costs-renewed = Продлено
ui-costs-renew = Продлено…
ui-costs-edit = Изменить…
ui-costs-delete = Удалить…
ui-costs-more = Другие действия
ui-costs-other-currency = Другие валюты…
ui-costs-failed = Не удалось прочитать расходы
ui-costs-no-hosts = Нет связанных хостов
ui-costs-no-notes = Нет заметок
ui-costs-registry = Реестр
ui-costs-pick-hosts = Выберите хосты (необязательно)
ui-costs-pick-hosts-hint = Если один заказ включает несколько машин, можно связать несколько хостов
ui-costs-due = Срок оплаты
ui-costs-new-due = Новый срок оплаты
ui-costs-source = Источник даты
ui-costs-by-hand = Вручную
ui-costs-auto-renew = Автопродление
ui-costs-on = Вкл.
ui-costs-off = Выкл.
ui-costs-optional = Необязательно
ui-costs-vendors = Уже указанные поставщики
ui-costs-price-currency = Валюта
ui-costs-cycle = Период оплаты
ui-costs-cycle-month = Ежемесячно
ui-costs-cycle-quarter = Ежеквартально
ui-costs-cycle-half-year = Раз в полгода
ui-costs-cycle-year = Ежегодно
ui-costs-cycle-two-years = Раз в 2 года
ui-costs-cycle-three-years = Раз в 3 года
ui-costs-cycle-custom = Другой
ui-costs-cycle-once = Разовый
ui-costs-cycle-usage = По факту
ui-costs-every = Каждые
ui-costs-unit = Единица
ui-costs-unit-day = Дни
ui-costs-unit-month = Месяцы
ui-costs-unit-year = Годы
ui-costs-domains-hint = По одному в строке, без поддоменов
ui-costs-results = Результаты
ui-costs-domains-note = Цена, способ продления и поставщик относятся ко всем доменам выше; позже их можно изменить по отдельности
ui-costs-reminders = Напоминания
ui-costs-reminders-hint = Отправляются, только когда Rokan запущен и не заблокирован. Пропущенные придут при следующем открытии
ui-costs-totals = Итоги
ui-date-placeholder = ГГГГ-ММ-ДД
ui-date-calendar = Открыть календарь
ui-date-previous-month = Предыдущий месяц
ui-date-next-month = Следующий месяц
ui-costs-reminder-days =
    { $n ->
        [one] За { $n } день
        [few] За { $n } дня
       *[many] За { $n } дней
    }
hosts-column-expires = Срок
costs-all = Все расходы
costs-of-hosts = Расходы на хосты
costs-of-domains = Расходы на домены
costs-unrecorded = Хосты без записей
costs-undated = Без даты окончания
costs-scope-all = Все
costs-scope-hosts = Хосты
costs-scope-domains = Домены
costs-scope-vendors = Поставщики
costs-scope-missing = Нужно дополнить
costs-yearly = В год
costs-monthly = В среднем в месяц
costs-soon = Срок в ближайшие 30 дней
costs-expired-included = включая просроченные: { $count }
costs-rates = Курсы на { $date } · справочные курсы Европейского центрального банка, только для оценки
costs-rates-stale = Курсы на { $date }, сейчас обновить не удаётся
costs-own-currencies = В исходных валютах
costs-skipped = Не учтено: { $items }
costs-unpriced = без цены: { $count }
costs-once-count = разовые: { $count }
costs-unrated = { $amount } (нет курса)
costs-currency = Пересчёт: { $currency }
costs-currency-none = Не пересчитывать
costs-column-name = Название
costs-column-vendor = Поставщик
costs-column-price = Цена продления
costs-column-monthly = В месяц
costs-column-due = Срок
costs-column-left = Осталось
costs-column-renewal = Продление
costs-section-expired = Просрочено
costs-section-soon = В течение 30 дней
costs-section-later = Позже
costs-section-none = Без срока
costs-hosts-count = Хосты: { $count }
costs-unset = Не указано
costs-once = Разовый
costs-usage = По факту
costs-auto = Авто
costs-manual = Вручную
costs-days =
    { $count ->
        [one] { $count } день
        [few] { $count } дня
        [many] { $count } дней
       *[other] { $count } дня
    }
costs-today = Срок сегодня
costs-overdue =
    { $count ->
        [one] { $count } день назад
        [few] { $count } дня назад
        [many] { $count } дней назад
       *[other] { $count } дня назад
    }
costs-price-month = { $price } / мес.
costs-price-quarter = { $price } / квартал
costs-price-half-year = { $price } / полгода
costs-price-year = { $price } / год
costs-price-days = { $price } / { $count } дн.
costs-price-months = { $price } / { $count } мес.
costs-price-years =
    { $count ->
        [one] { $price } / { $count } год
        [few] { $price } / { $count } года
        [many] { $price } / { $count } лет
       *[other] { $price } / { $count } года
    }
costs-price-usage = ~{ $price } / мес.
costs-renewal = Продление
costs-renewal-auto = Автоматическое
costs-renewal-manual = Ручное
costs-converted-title = В пересчёте
costs-converted = { $month } / мес. · { $year } / год
costs-registry-expires = Дата окончания
costs-registrar = Регистратор
costs-status = Статус
costs-looked = Последний запрос
costs-unpublished = Не публикуется
costs-phase-active = Активен
costs-phase-auto-renewed = Льготный период автопродления
costs-phase-redemption = Период восстановления
costs-phase-pending-delete = Ожидает удаления
costs-unregistered = Не зарегистрирован
costs-unpublished-note = Реестр не публикует дату окончания. Укажите её вручную и обновите после продления.
costs-unconfirmed = Продление не подтверждено.
costs-unconfirmed-note = Реестр автоматически продлил срок до { $date }. Без оплаты продление отменят
costs-redemption = Домен в периоде восстановления и скоро будет удалён.
costs-redemption-note = Возможность и стоимость восстановления уточните у регистратора
costs-pinned-note = Дата окончания указана вручную. В реестре — { $date }.
costs-not-found = В реестре нет такого домена. Проверьте написание.
costs-not-found-note = Укажите зарегистрированный домен без поддомена
costs-offline = Не удаётся связаться с реестром. Запрос будет повторён автоматически.
costs-offline-once = Не удаётся связаться с реестром.
costs-offline-note = Последний успешный запрос: { $time }
costs-limited = Слишком много запросов. Следующая попытка — после { $time }.
costs-limited-once = Слишком много запросов. Повторите позже.
costs-refused = Реестр отклоняет запросы. Укажите дату вручную и обновите после продления.
costs-unreadable = Не удалось распознать ответ реестра. Укажите дату вручную.
costs-unsupported = Для этого суффикса нет службы запросов. Укажите дату вручную и обновите после продления.
costs-empty = Расходов нет
costs-empty-note = Записывайте цены продления и сроки хостов и доменов. Уведомления приходят до окончания срока.
costs-no-match = Подходящих расходов нет
costs-all-recorded = Расходы записаны для всех хостов
costs-read-failed = Не удалось прочитать хранилище. Записи не изменены.
costs-delete = Удалить запись о расходах «{ $name }»?
costs-delete-host = Цена, срок и заметки будут удалены, напоминания прекратятся. Связанные хосты не изменятся.
costs-delete-domain = Цена, срок и заметки будут удалены, напоминания и запросы прекратятся. Сам домен не изменится.
costs-host-none = Нет записи
costs-host-shared = { $name } · общий для хостов: { $count }
costs-notice-ahead =
    { $count ->
        [one] Срок через { $count } день ({ $date })
        [few] Срок через { $count } дня ({ $date })
        [many] Срок через { $count } дней ({ $date })
       *[other] Срок через { $count } дня ({ $date })
    }
costs-notice-tomorrow = Срок завтра ({ $date })
costs-notice-price = { $text }, продление { $price }
costs-notice-today = Срок сегодня, продления ещё не было
costs-notice-overdue =
    { $count ->
        [one] Просрочено на { $count } день, продления ещё не было
        [few] Просрочено на { $count } дня, продления ещё не было
        [many] Просрочено на { $count } дней, продления ещё не было
       *[other] Просрочено на { $count } дня, продления ещё не было
    }
costs-notice-auto =
    { $count ->
        [0] Автопродление сегодня ({ $date })
        [one] Автопродление через { $count } день ({ $date })
        [few] Автопродление через { $count } дня ({ $date })
        [many] Автопродление через { $count } дней ({ $date })
       *[other] Автопродление через { $count } дня ({ $date })
    }
costs-notice-auto-price = { $text }, { $price }
costs-notice-many = Скоро срок: { $count }
costs-notice-names = { $names } и другие, всего { $count }
costs-form-host = Расходы на хост
costs-form-domains = Добавление доменов
costs-form-edit = Изменение «{ $name }»
costs-form-renew = Отметить «{ $name }» как продлённое
costs-form-add-count = Добавить: { $count }
costs-form-estimate = Оценка за месяц
costs-form-yearly = В пересчёте { $price } / год
costs-form-vendor-hint = По умолчанию — регистратор
costs-form-lookup-note = При запросе домен передаётся соответствующему реестру. Запросы к некоторым реестрам не шифруются. Автоматические запросы можно отключить в разделе «Настройки · Расходы».
costs-form-manual-note = В реестре — { $date }. Дата, указанная вручную, больше не обновляется автоматически.
costs-form-renew-price = Цена продления ({ $currency })
costs-form-renew-note = Прежний срок: { $date }, период: { $cycle }. Если цена изменилась, укажите её здесь. Дальше действует новая цена.
costs-form-no-name = Введите название
costs-form-long-name = Слишком длинное название
costs-form-invalid-amount = Введите корректную сумму
costs-form-large-amount = Слишком большая сумма
costs-form-precise-amount = { $currency }: знаков после запятой не более { $count }
costs-form-invalid-every = Допустимо 1–{ $max }
costs-form-invalid-date = Введите корректную дату, например 2027-01-01
costs-form-long-notes = Слишком длинные заметки
costs-form-no-domains = Введите хотя бы один домен
costs-form-many-domains = За один раз можно добавить доменов: { $max }. Остальные не показаны
costs-result-asking = Выполняется запрос
costs-result-waiting = Ожидает запроса
costs-result-not-asked = Не запрашивался
costs-result-unpublished = Реестр не публикует дату окончания
costs-result-refused = Реестр отклоняет запросы
costs-result-unsupported = Для этого суффикса нет службы запросов
costs-result-failed = Запрос не удался и будет повторён автоматически
costs-result-unreadable = Не удалось распознать ответ реестра
costs-result-not-found = В реестре нет такого домена. Укажите зарегистрированный домен
costs-result-recorded = Запись уже есть, повторно не добавляется
costs-result-invalid = Недопустимый домен
currency-cny = китайский юань
currency-usd = доллар США
currency-eur = евро
currency-gbp = фунт стерлингов
currency-jpy = японская иена
currency-hkd = гонконгский доллар
currency-twd = новый тайваньский доллар
currency-krw = южнокорейская вона
currency-sgd = сингапурский доллар
currency-rub = российский рубль
currency-aud = австралийский доллар
currency-cad = канадский доллар
currency-nzd = новозеландский доллар
currency-chf = швейцарский франк
currency-sek = шведская крона
currency-nok = норвежская крона
currency-dkk = датская крона
currency-isk = исландская крона
currency-pln = польский злотый
currency-czk = чешская крона
currency-huf = венгерский форинт
currency-ron = румынский лей
currency-uah = украинская гривна
currency-kzt = казахстанский тенге
currency-try = турецкая лира
currency-ils = новый израильский шекель
currency-aed = дирхам ОАЭ
currency-inr = индийская рупия
currency-idr = индонезийская рупия
currency-myr = малайзийский ринггит
currency-php = филиппинское песо
currency-thb = тайский бат
currency-vnd = вьетнамский донг
currency-brl = бразильский реал
currency-mxn = мексиканское песо
currency-zar = южноафриканский рэнд
win-setup-key-mismatch = Ключ хоста не совпадает с данными для подключения, поэтому подключение остановлено. Выполните команду на этом хосте ещё раз и вставьте новые данные.
win-setup-entry = Добавить хост Windows…
win-setup-title = Добавить хост Windows
win-setup-step-open = Откройте PowerShell от имени администратора на компьютере с Windows
win-setup-step-open-note = Щёлкните правой кнопкой мыши кнопку «Пуск» и выберите «Windows PowerShell (администратор)» или «Терминал (администратор)»
win-setup-step-run = Выполните эту команду
win-setup-run-note = Обычно занимает 2–5 минут, достаточно выполнить один раз
win-setup-does-install = Устанавливает и запускает сервер OpenSSH. Вход только по ключам SSH, вход по паролю отключён
win-setup-does-keep = Настройки существующего сервера OpenSSH сохраняются, добавляется только открытый ключ этого Rokan
win-setup-source = Разрешить подключения
win-setup-source-lan = Из локальной сети
win-setup-source-tailscale = Из локальной сети и Tailscale
win-setup-source-any = С любого адреса
win-setup-any-warning = При выборе «С любого адреса» попытаться подключиться сможет любое устройство, которому доступен этот хост. Сервер, настроенный Rokan, по-прежнему принимает только ключи SSH.
win-setup-step-paste = Вставьте данные для подключения, показанные в конце
win-setup-paste-hint = Содержат отпечаток ключа хоста, который проверяется при первом подключении
win-setup-placeholder = пользователь@адрес:порт отпечаток
win-setup-agent = Установить агент после подключения
win-setup-agent-note = Работает с системными правами, нужен для мониторинга и просмотра рабочего стола
win-setup-incomplete = Данные для подключения неполные. Вставьте всю последнюю строку, показанную командой.
win-setup-unreachable = Не удалось подключиться к { $address }. Убедитесь, что оба устройства находятся в одной локальной сети и хост не в спящем режиме.
win-setup-connecting = Подключение…
win-setup-key-name = Хост Windows (не используется)
win-agent-absent = Установите агент, чтобы видеть мониторинг, процессы и рабочий стол.
win-agent-root-note = Агент работает с системными правами.
win-agent-admin = Для установки агента нужна учётная запись администратора.
win-agent-admin-note = Текущая учётная запись { $user } не является администратором. Терминал и файлы остаются доступны.
win-agent-old = Этот хост не поддерживает агент.
win-agent-old-note = Агенту требуется 64-разрядная Windows 10 1809, Windows Server 2019 или более поздняя версия, а оболочкой SSH по умолчанию должна быть PowerShell или командная строка.
win-agent-blocked = Защитное ПО на хосте удалило файл агента. Разрешите его в защитном ПО и повторите попытку.
win-agent-undone = Агент не запустился. Установка отменена.
win-agent-stopped = Агент не запущен.
win-agent-uninstall-body = Мониторинг, просмотр рабочего стола и доступ ИИ к рабочему столу будут остановлены. Удаление одного агента не затрагивает подключения SSH.
win-openssh-remove = Также удалить сервер OpenSSH
win-openssh-remove-note = После удаления подключиться к этому хосту нельзя
win-openssh-removing = Удаление сервера OpenSSH…
win-openssh-removed = Сервер OpenSSH удалён с хоста «{ $host }». Перезапустите хост, чтобы завершить очистку.
win-openssh-failed = Не удалось удалить сервер OpenSSH с хоста «{ $host }».
win-openssh-unconfirmed = Не удалось проверить, удалён ли сервер OpenSSH на хосте «{ $host }».
desktop-section = Рабочие столы
desktop-loading = Загрузка рабочего стола
desktop-locked = Экран заблокирован
desktop-locked-note = Появится после разблокировки
desktop-no-user = Нет вошедшего пользователя
desktop-no-user-note = Появится после входа
desktop-other-user = Используется другим пользователем
desktop-other-user-note = Появится после выхода этого пользователя
desktop-stopped = Просмотр остановлен
desktop-stopped-note = Остановлен пользователем этого хоста
desktop-reopen = Включить снова
desktop-off = Просмотр выключен
desktop-open = Включить
desktop-needs-agent = Агент не установлен
desktop-needs-agent-note = Рабочий стол и показатели появятся после установки
desktop-agent-unsupported = Хост не поддерживает агент
desktop-agent-system-note = Требуется 64-разрядная Windows 10 1809, Windows Server 2019 или новее
desktop-agent-shell-note = Оболочкой SSH по умолчанию должна быть PowerShell или командная строка
desktop-agent-admin = Нужна учётная запись администратора
desktop-agent-admin-note = { $user } не является администратором и не может установить агент
desktop-agent-stopped = Агент не запущен
desktop-agent-newer = Версия агента новее
desktop-agent-newer-note = Обновите Rokan, чтобы использовать агент
desktop-failed = Не удалось загрузить рабочий стол
desktop-no-metrics = Нет данных о нагрузке
desktop-open-files = Открыть панель файлов
desktop-close-preview = Выключить просмотр
desktop-open-preview = Включить просмотр
desktop-cards-option = Показывать хосты с рабочим столом карточками
desktop-metrics-note = Показатели на карточках соответствуют выбранным столбцам
desktop-monitors = Дисплеи: { $n }
desktop-monitor = Дисплей { $n }
desktop-user = Вошедший пользователь
desktop-preview-setting = Показывать рабочий стол в обзоре
desktop-next-monitor = Сменить дисплей, сейчас { $n } из { $total }
desktop-picture = Рабочий стол { $host }
desktop-ai-setting = Разрешить ИИ использовать рабочий стол
desktop-ai-note = Ключу доступа также нужно разрешение на рабочий стол
desktop-ai-stopped = Остановлено пользователем этого хоста · { $when }
desktop-ai-allow = Разрешить снова
desktop-setting-failed = Не удалось изменить настройки рабочего стола «{ $host }» — { $reason }
win-manage-install-note = В Windows агент позволяет следить за хостом, просматривать процессы и службы и видеть рабочий стол.

ui-nav-plugins = Плагины
ui-plugins-search = Поиск плагинов
ui-plugins-all = Все плагины
ui-plugins-place = Где работает
ui-plugins-about = Описание
ui-plugins-facts = Сведения
ui-plugins-themes = Цветовые темы
ui-plugins-from = Из плагина
ui-plugins-open-host = Открыть страницу плагина на этом хосте
ui-plugins-updates-count = Есть обновления: { $n }
