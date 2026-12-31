# Security Policy

## Supported versions

| Version | Supported |
|---|---|
| 1.0.x | ✅ |
| < 1.0 | ❌ |

## Reporting a vulnerability

Please do **not** open a public issue for security vulnerabilities.

1. Use GitHub's **Private vulnerability reporting** (Security tab → Report a vulnerability), or
2. Contact the repository owner via GitHub.

Include: affected version, reproduction steps, and impact. You will get an initial
response within 7 days.

## Scope notes

- NetPulse is a local-first desktop application: it stores all data in
  `%LOCALAPPDATA%\NetPulse` and requires no accounts.
- The only outbound network requests are: connectivity probes (ICMP/TCP to your configured
  ping target, default `1.1.1.1`), the manual HTTPS speed test (Cloudflare endpoints, user
  initiated), and the cached ISP/public-IP lookup (`ipinfo.io`, at most once per session).
- No telemetry, no analytics, no background speed tests.
