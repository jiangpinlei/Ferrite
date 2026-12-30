# Security Policy / 安全政策

## Supported versions / 受支持版本

Only the latest release (and the `main` branch) receives security fixes.

目前仅最新正式版本（以及 `main` 分支）会获得安全修复。

| Version | Supported |
|---------|-----------|
| Latest `0.1.x` / `main` | Yes |

## Reporting a vulnerability / 如何报告漏洞

**Please do not open public issues for security vulnerabilities.**
**请不要通过公开 Issue 报告安全漏洞。**

- **Preferred**: Use GitHub's private vulnerability reporting: [Report a vulnerability](https://github.com/jiangpinlei/Ferrite/security/advisories/new) (or **Security** tab → **Advisories** → **Report a vulnerability**).
- **Alternative**: Contact the repository owner privately via their GitHub profile contact options. Avoid including exploit details in public messages before a fix is available.

When reporting, please include:
1. The affected version or commit hash and operating system.
2. A clear description of the issue and its impact.
3. Steps to reproduce, or a minimal sample file / regex / configuration that triggers the problem.

我们承诺在收到报告后 **7 天内确认收到**，并争取在 **30 天内** 给出修复或缓解方案。修复发布后会在 Changelog 中注明（如你愿意，会署名致谢）。

## Scope / 关注范围

Areas of particular interest:
- File parsing, encoding conversion and `mmap` boundary handling on malformed or very large files (`ferrite-core`).
- Regular-expression search/replace denial-of-service (`ferrite-core`, `ferrite-cli`).
- Path traversal or unintended file writes during Find & Replace in Files, session restore, or asset-pack loading (`ferrite-app`, `ferrite-plugin`).
- Unsafe shell invocation when opening URLs or external files.

Note that native plugins run in-process with the editor's privileges; only install asset packs and plugins from sources you trust.
