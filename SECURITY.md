# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :---: |
| `1.1.x` | ✅ |
| `1.0.x` | ✅ |
| `< 1.0` | ❌ |

## Reporting a Vulnerability

Please do **not** open a public issue for security vulnerabilities.

1. Use GitHub's **Private Vulnerability Reporting** (**Security** tab → **Report a vulnerability**), or
2. Contact the repository owner directly via GitHub.

Please include: affected version, reproduction steps, and impact. Expect an initial response within **7 days**.

## Outbound Network & Trust Model

NetPulse is a **local-first** desktop application. All telemetry and history stay in `%LOCALAPPDATA%\NetPulse` with no user accounts, no analytics, and no telemetry.

| Outbound Target | Trigger | Safety Controls |
| :--- | :--- | :--- |
| Configured ping target (default `1.1.1.1`) | Background | Native `IcmpSendEcho` / TCP-443 fallback only |
| Cloudflare speed test endpoints | **Manual click only** | Never runs in the background |
| `ipinfo.io` | On-demand (cached) | At most once per session for ISP/public IP |
| `api.github.com/repos/SudhirDevOps1/NETPULSE/releases/latest` | **Manual click only** | 12 s timeout, read-only, no auth/telemetry |
| `github.com/SudhirDevOps1/NETPULSE/releases/download/...` | **Manual click only** | Exact prefix + `.exe` suffix check, `<tag>/<asset>` segment check, 256 MiB cap, `> 1 MiB` + `MZ` PE header check, atomic rename |
