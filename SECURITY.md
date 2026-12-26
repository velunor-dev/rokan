# Security policy

Only the latest released version of Rokan receives security fixes.

## Report a vulnerability

**Do not report vulnerabilities in public issues, discussions or pull requests.** The preferred channel is GitHub’s private vulnerability reporting for this repository. Open the **Security** tab, select **Report a vulnerability** and submit the report privately.

If you cannot use GitHub’s private reporting form, email security@rokan.dev. We will acknowledge your report as soon as possible.

Include the affected Rokan version, client and host operating systems, any privileges required, steps to reproduce the issue and the expected impact. Use test data and remove credentials, private keys, recovery words and identifying host information from examples and logs.

## Areas of particular concern

The optional agent runs as root on managed Linux and macOS hosts and as the system account on Windows. A flaw in how it accepts or authorizes requests can affect the entire host. The following areas are of particular concern.

- Agent protocol parsing, caller authentication and authorization of privileged operations.
- Unix socket, Windows named pipe and directory permissions, peer identity checks and isolation between accounts or sessions.
- Local data encryption, credential storage, key handling, backups and recovery.
