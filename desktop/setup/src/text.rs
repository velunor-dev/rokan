use windows::Win32::Globalization::GetUserDefaultUILanguage;

pub struct Text {
    pub failed: &'static str,
    pub busy: &'static str,
    pub newer: &'static str,
    pub quit: &'static str,
}

pub fn messages() -> Text {
    match unsafe { GetUserDefaultUILanguage() } & 0x3ff {
        0x04 => Text {
            failed: "Rokan 安装程序未能完成操作",
            busy: "Rokan 安装程序正在运行，请稍后重试。",
            newer: "已安装较新版本的 Rokan。",
            quit: "请先退出 Rokan，再运行安装程序。",
        },
        0x11 => Text {
            failed: "Rokan のセットアップに失敗しました",
            busy: "Rokan セットアップは実行中です。後でもう一度お試しください。",
            newer: "新しいバージョンの Rokan が既にインストールされています。",
            quit: "Rokan を終了してから、インストーラーを実行してください。",
        },
        0x12 => Text {
            failed: "Rokan 설치 작업을 완료하지 못했습니다",
            busy: "Rokan 설치 프로그램이 실행 중입니다. 나중에 다시 시도하세요.",
            newer: "더 최신 버전의 Rokan이 이미 설치되어 있습니다.",
            quit: "Rokan을 종료한 후 설치 프로그램을 실행하세요.",
        },
        0x19 => Text {
            failed: "Программе установки Rokan не удалось завершить операцию",
            busy: "Установка Rokan уже выполняется. Повторите попытку позже.",
            newer: "Уже установлена более новая версия Rokan.",
            quit: "Закройте Rokan и снова запустите программу установки.",
        },
        _ => Text {
            failed: "Rokan Setup could not complete the operation",
            busy: "Rokan Setup is already running. Try again later.",
            newer: "A newer version of Rokan is already installed.",
            quit: "Quit Rokan before running the installer.",
        },
    }
}
