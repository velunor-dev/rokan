# Rokan

[![English](https://img.shields.io/badge/English-6E7781?style=flat-square)](README.md)
[![简体中文](https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-6E7781?style=flat-square)](README.zh-Hans.md)
[![日本語](https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-6E7781?style=flat-square)](README.ja.md)
[![한국어](https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-0969DA?style=flat-square)](README.ko.md)
[![Русский](https://img.shields.io/badge/%D0%A0%D1%83%D1%81%D1%81%D0%BA%D0%B8%D0%B9-6E7781?style=flat-square)](README.ru.md)

Rokan은 SSH 클라이언트로, 터미널, 파일 전송, 서버 관리를 하나의 창에 모았습니다.

Mac 앱은 SwiftUI와 AppKit으로 만든 네이티브 앱이고, Windows와 Linux 앱은 [GPUI](https://www.gpui.rs)로 화면을 그립니다. 모두 같은 Rust 코어를 사용합니다.

웹사이트: [rokan.dev](https://rokan.dev)

<table>
  <tr>
    <td width="33%" align="center"><img src="docs/images/overview.ko.webp" alt="개요"><br>개요</td>
    <td width="33%" align="center"><img src="docs/images/terminal.ko.webp" alt="터미널과 파일"><br>터미널과 파일</td>
    <td width="33%" align="center"><img src="docs/images/topology.ko.webp" alt="터널 토폴로지"><br>터널 토폴로지</td>
  </tr>
  <tr>
    <td width="33%" align="center"><img src="docs/images/containers.ko.webp" alt="컨테이너"><br>컨테이너</td>
    <td width="33%" align="center"><img src="docs/images/sites.ko.webp" alt="사이트와 인증서"><br>사이트와 인증서</td>
    <td width="33%" align="center"><img src="docs/images/ai.ko.webp" alt="AI 액세스 키"><br>AI 액세스 키</td>
  </tr>
</table>

## Rokan을 만든 이유

서버 몇 대를 관리하려면 터미널, 파일 전송 도구, 서버 관리 패널을 함께 열어 두어야 할 때가 많습니다. Rokan은 이 모든 일을 하나로 해내는 도구가 있으면 좋겠다는 바람에서 시작했습니다. 지키려는 것은 세 가지입니다.

- **가볍게**: 코어는 Rust로 작성했고, 어느 앱도 브라우저를 내장하지 않습니다.
- **안전하게**: 비밀번호와 개인 키는 사용자의 컴퓨터에 암호화해 저장하고, 클라우드 백업은 암호화한 뒤에 업로드합니다. 클라이언트는 오픈 소스입니다.
- **빠짐없이**: 터미널, 파일, 모니터링, 사이트, 방화벽, 컨테이너를 하나의 창에서 다룹니다.

## 기능

- 호스트를 정리하고, 터미널을 분할하고, 연결이 끊긴 뒤 SSH 세션을 이어서 사용합니다.
- SFTP로 파일을 전송하고, 원격 파일을 내장 편집기나 외부 편집기로 편집하고, 포트를 포워딩합니다.
- 저장한 명령을 여러 호스트에서 실행합니다.
- 리소스와 서버 간 지연 시간을 모니터링하고, 경로를 테스트하고, 벤치마크를 비교하고, Docker 컨테이너를 관리합니다.
- Linux 서비스, 방화벽, nginx 사이트, 인증서를 관리하고, Redis나 PostgreSQL 같은 플러그인을 온라인 카탈로그에서 설치합니다.
- TLS 또는 WireGuard를 통해 한 서버의 포트를 다른 서버로 포워딩합니다.
- 명령 하나로 Windows 호스트를 추가하고, 개요에서 데스크톱을 미리 보고, 리소스와 프로세스, 서비스를 확인합니다.
- 서버와 도메인의 비용과 만료일을 기록하고, 만료 전에 알림을 받습니다.
- 호스트와 설정을 암호화해 파일이나 Rokan 계정에 백업합니다.
- MCP 또는 `rokan` CLI로 로컬 AI 도구에 범위가 제한된 접근 권한을 줍니다. 허용하면 Windows 호스트의 데스크톱도 조작할 수 있습니다.

## 시스템 요구 사항

- macOS 14 이상(Apple 실리콘 또는 Intel)
- Windows 10 버전 1809 이상(x64)
- Linux(x86-64 또는 ARM64, GNOME 또는 KDE): Ubuntu 22.04, Debian 12, Fedora 40 이상

선택적으로 설치하는 에이전트는 다음 서버를 지원합니다.

- systemd를 사용하는 Linux(x86-64, ARM64)
- macOS(Apple 실리콘, Intel)
- Windows 10 버전 1809, Windows Server 2019 이상(x86-64)

**에이전트는 root로 실행되며**, Windows에서는 시스템 계정으로 실행됩니다. 신뢰할 수 있는 관리자에게만 권한을 부여하세요.

Rokan은 계정 없이도 사용할 수 있습니다. 로그인과 클라우드 백업은 rokan.dev 서비스를 이용하며, 서비스 코드는 이 저장소에 포함되어 있지 않습니다.

## 설치

[![macOS용 다운로드](https://img.shields.io/badge/macOS-%EB%8B%A4%EC%9A%B4%EB%A1%9C%EB%93%9C-0969DA?style=for-the-badge&logo=apple&logoColor=white)](https://rokan.dev/releases/macos/latest) [![Windows용 다운로드](https://img.shields.io/badge/Windows-%EB%8B%A4%EC%9A%B4%EB%A1%9C%EB%93%9C-0969DA?style=for-the-badge)](https://rokan.dev/releases/windows/latest) [![Linux용 다운로드](https://img.shields.io/badge/Linux-%EB%8B%A4%EC%9A%B4%EB%A1%9C%EB%93%9C-0969DA?style=for-the-badge&logo=linux&logoColor=white)](https://rokan.dev/releases/linux/latest)

모든 버전은 [GitHub 릴리스 페이지](https://github.com/velunor-dev/rokan/releases)에 있습니다. Mac과 Linux에서는 터미널로도 설치할 수 있습니다.

```sh
# macOS
curl -fsSL https://rokan.dev/install.sh | sh
# Linux
curl -fsSL https://rokan.dev/releases/linux/install.sh | sh
```

Linux에서 이 명령은 Rokan을 홈 폴더에 설치하고, 이후에는 앱 안에서 업데이트합니다. deb와 rpm 패키지는 모든 사용자용으로 설치하고 소프트웨어 소스를 추가하므로, 시스템과 함께 업데이트됩니다.

macOS 앱은 자체 서명되었고 Apple의 공증을 받지 않았습니다. macOS와 Windows 설치 프로그램도 서명되지 않았으므로, 다운로드한 설치 프로그램을 열면 macOS와 Windows에서 경고가 표시됩니다. 계속하려면 다음과 같이 하세요.

- macOS: ‘시스템 설정’ → ‘개인정보 보호 및 보안’을 열고 ‘그래도 열기’를 클릭합니다.
- Windows: ‘추가 정보’ → ‘실행’을 클릭합니다.

## 로드맵

다음 버전:

- 성능 개선: 더 빠른 시작과 반응, 더 적은 메모리 사용

이후:

- Apache 시각적 설정을 포함한 더 많은 서버 관리 도구
- 클라우드 모니터링과 경고 알림
- 모바일 앱과 기기 간 동기화

## 기여

빌드 방법과 검사 절차는 [기여 가이드](CONTRIBUTING.md)(영어)를 참고하세요. 처음 기여하는 분은 [기여자 라이선스 계약](CLA.md)(영어)에 서명해야 합니다.

## 보안

취약점은 [SECURITY.md](SECURITY.md)(영어)의 안내에 따라 비공개로 신고하고, 공개 이슈에는 올리지 마세요.

## 라이선스

Rokan은 [GPL-3.0-only](LICENSE)로 제공됩니다.

## 상표

배포판 이름과 로고는 각 소유자의 자산입니다. [배포판 아이콘 출처](apple/RokanKit/Sources/RokanViews/Resources/Distributions/README.md)(영어)를 참고하세요.

## 문의

hello@rokan.dev
