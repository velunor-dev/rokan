# Rokan

[![English](https://img.shields.io/badge/English-6E7781?style=flat-square)](README.md)
[![简体中文](https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-6E7781?style=flat-square)](README.zh-Hans.md)
[![日本語](https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-0969DA?style=flat-square)](README.ja.md)
[![한국어](https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-6E7781?style=flat-square)](README.ko.md)
[![Русский](https://img.shields.io/badge/%D0%A0%D1%83%D1%81%D1%81%D0%BA%D0%B8%D0%B9-6E7781?style=flat-square)](README.ru.md)

Rokan は SSH クライアントです。ターミナル、ファイル転送、サーバー管理を 1 つのウインドウにまとめています。

Mac 版は SwiftUI と AppKit で作られたネイティブアプリです。Windows 版と Linux 版は [GPUI](https://www.gpui.rs) で画面を描画します。いずれも同じ Rust のコアで動作します。

ウェブサイト：[rokan.dev](https://rokan.dev)

<table>
  <tr>
    <td width="33%" align="center"><img src="docs/images/overview.ja.webp" alt="概要"><br>概要</td>
    <td width="33%" align="center"><img src="docs/images/terminal.ja.webp" alt="ターミナルとファイル"><br>ターミナルとファイル</td>
    <td width="33%" align="center"><img src="docs/images/topology.ja.webp" alt="トンネルのトポロジー"><br>トンネルのトポロジー</td>
  </tr>
  <tr>
    <td width="33%" align="center"><img src="docs/images/containers.ja.webp" alt="コンテナ"><br>コンテナ</td>
    <td width="33%" align="center"><img src="docs/images/sites.ja.webp" alt="サイトと証明書"><br>サイトと証明書</td>
    <td width="33%" align="center"><img src="docs/images/ai.ja.webp" alt="AI のアクセスキー"><br>AI のアクセスキー</td>
  </tr>
</table>

## Rokan を作った理由

数台のサーバーを管理するだけでも、ターミナル、ファイル転送ツール、サーバー管理パネルを同時に開いておくことになりがちです。Rokan は、そのすべてを 1 つでこなすツールが欲しいという思いから生まれました。大切にしているのは次の 3 点です。

- **軽い**：コアは Rust で書かれ、どのアプリにもブラウザーを内蔵していません。
- **安全**：パスワードと秘密鍵は手元のコンピューターで暗号化して保存します。クラウドバックアップは暗号化してから送信します。クライアントはオープンソースです。
- **何でもそろう**：ターミナル、ファイル、監視、サイト、ファイアウォール、コンテナを 1 つのウインドウで扱えます。

## 機能

- ホストを整理し、ターミナルを分割し、切断後に SSH セッションを再開できます。
- SFTP でファイルを転送し、リモートのファイルを内蔵エディタや外部エディタで編集し、ポートを転送できます。
- 保存したコマンドを複数のホストで実行できます。
- リソースとサーバー間の遅延を監視し、経路をテストし、ベンチマークを比較し、Docker コンテナを管理できます。
- Linux のサービス、ファイアウォール、nginx のサイト、証明書を管理し、Redis や PostgreSQL などのプラグインをオンラインカタログからインストールできます。
- TLS または WireGuard 経由で、サーバーのポートを別のサーバーへ転送できます。
- コマンド 1 つで Windows ホストを追加し、概要でデスクトップをプレビューし、リソース、プロセス、サービスを確認できます。
- サーバーとドメインの費用と有効期限を記録し、期限前に通知を受け取れます。
- ホストと設定を暗号化し、ファイルまたは Rokan アカウントにバックアップできます。
- MCP または `rokan` CLI を通じて、ローカルの AI ツールに範囲を限定したアクセスを許可できます。許可すれば Windows ホストのデスクトップも操作できます。

## 動作環境

- macOS 14 以降（Apple シリコンまたは Intel）
- Windows 10 バージョン 1809 以降（x64）
- Linux（x86-64 または ARM64、GNOME または KDE）：Ubuntu 22.04、Debian 12、Fedora 40 以降

任意でインストールするエージェントは、次のサーバーに対応しています。

- systemd を使う Linux（x86-64、ARM64）
- macOS（Apple シリコン、Intel）
- Windows 10 バージョン 1809、Windows Server 2019 以降（x86-64）

**エージェントは root として動作します**（Windows ではシステムアカウント）。信頼できる管理者だけを承認してください。

Rokan はアカウントなしで使えます。ログインとクラウドバックアップには rokan.dev のサービスを使います。サービス側のコードはこのリポジトリに含まれていません。

## インストール

[![macOS 版をダウンロード](https://img.shields.io/badge/macOS-%E3%83%80%E3%82%A6%E3%83%B3%E3%83%AD%E3%83%BC%E3%83%89-0969DA?style=for-the-badge&logo=apple&logoColor=white)](https://rokan.dev/releases/macos/latest) [![Windows 版をダウンロード](https://img.shields.io/badge/Windows-%E3%83%80%E3%82%A6%E3%83%B3%E3%83%AD%E3%83%BC%E3%83%89-0969DA?style=for-the-badge)](https://rokan.dev/releases/windows/latest) [![Linux 版をダウンロード](https://img.shields.io/badge/Linux-%E3%83%80%E3%82%A6%E3%83%B3%E3%83%AD%E3%83%BC%E3%83%89-0969DA?style=for-the-badge&logo=linux&logoColor=white)](https://rokan.dev/releases/linux/latest)

すべてのバージョンは [GitHub のリリースページ](https://github.com/velunor-dev/rokan/releases)にあります。Mac と Linux ではターミナルからもインストールできます。

```sh
# macOS
curl -fsSL https://rokan.dev/install.sh | sh
# Linux
curl -fsSL https://rokan.dev/releases/linux/install.sh | sh
```

Linux では、このコマンドは Rokan をホームフォルダーにインストールし、以後はアプリ内で更新します。deb と rpm のパッケージはすべてのユーザー向けにインストールし、ソフトウェアソースを追加するため、システムと一緒に更新されます。

macOS アプリは自己署名で、Apple の公証を受けていません。macOS と Windows のインストーラーも署名されていないため、ダウンロードしたインストーラーを開くと macOS と Windows が警告を表示します。続行するには、次の操作を行ってください。

- macOS：「システム設定」→「プライバシーとセキュリティ」を開き、「このまま開く」をクリックします。
- Windows：「詳細情報」→「実行」をクリックします。

## ロードマップ

次のバージョン：

- パフォーマンスの改善：起動と応答を速くし、メモリ使用量を減らします

その後：

- Apache の視覚的な設定を含む、サーバー管理ツールの拡充
- クラウドでの監視とアラート通知
- モバイルアプリとデバイス間の同期

## コントリビューション

ビルド方法とチェックについては[コントリビューションガイド](CONTRIBUTING.md)（英語）をご覧ください。初めて貢献する方は[コントリビューターライセンス契約](CLA.md)（英語）への署名が必要です。

## セキュリティ

脆弱性は [SECURITY.md](SECURITY.md)（英語）の手順に従って非公開で報告し、公開 issue には投稿しないでください。

## ライセンス

Rokan は [GPL-3.0-only](LICENSE) で提供されます。

## 商標

ディストリビューションの名称とロゴは、それぞれの所有者に帰属します。[ディストリビューションアイコンのクレジット](apple/RokanKit/Sources/RokanViews/Resources/Distributions/README.md)（英語）をご覧ください。

## お問い合わせ

hello@rokan.dev
