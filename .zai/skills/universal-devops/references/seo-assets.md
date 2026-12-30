# Icons, OpenGraph, SEO & indexing (web surface only)

Apply only when the repo has an HTML surface (site, docs, landing page, extension popup).
Base URL: `https://<owner>.github.io/<repo>/` unless a custom `CNAME` exists.

## Icon set (create missing, one SVG source)

Generate ONE `assets/icon.svg` (project monogram/logo on brand color), then a full static set:

| File | Size | Purpose |
|---|---|---|
| `favicon.ico` | 32×32 + 16×16 multi | legacy browsers |
| `favicon.svg` | — | modern browsers |
| `apple-touch-icon.png` | 180×180 | iOS |
| `icon-192.png` / `icon-512.png` | 192/512 | PWA/Android, webmanifest |
| `icon-16.png` / `icon-32.png` | 16/32 | explicit sizes |

Generate PNGs with Pillow (script committed as `scripts/gen_icons.py --self-test`) from the SVG;
if no rasterizer is available in the repo, commit the SVG + minimal PNGs generated locally and
note the regeneration command in README.

## Head meta block (insert into every HTML template's `<head>`, fill real values)

```html
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title><Project> — <one-line pitch></title>
<meta name="description" content="<<=160 chars, real pitch, no lorem>">
<link rel="canonical" href="<BASE_URL>/">
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="icon" href="/favicon.ico" sizes="32x32">
<link rel="apple-touch-icon" href="/apple-touch-icon.png">
<meta name="theme-color" content="<accent>">
<!-- OpenGraph -->
<meta property="og:type" content="website">
<meta property="og:site_name" content="<Project>">
<meta property="og:title" content="<Project> — <pitch>">
<meta property="og:description" content="<same description>">
<meta property="og:url" content="<BASE_URL>/">
<meta property="og:image" content="<BASE_URL>/og-image.png">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta property="og:locale" content="en_US">
<!-- Twitter -->
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:title" content="...">
<meta name="twitter:description" content="...">
<meta name="twitter:image" content="<BASE_URL>/og-image.png">
```

`og-image.png` (1200×630): generate from the banner SVG — project name + tagline centered,
brand gradient background. Use the image-generation or charts skill when available; else an SVG→PNG
pipeline; never hotlink an external placeholder service.

## JSON-LD structured data

```html
<script type="application/ld+json">
{
  "@context": "https://schema.org",
  "@type": "SoftwareApplication",
  "name": "<Project>",
  "operatingSystem": "<detected>",
  "applicationCategory": "<DeveloperApplication|MultimediaApplication|...>",
  "description": "...",
  "url": "<BASE_URL>/",
  "softwareVersion": "<current version>",
  "offers": { "@type": "Offer", "price": "0", "priceCurrency": "USD" }
}
</script>
```

Note: `softwareVersion` is a secondary version surface — keep it in scripts/version.py's sync list
if present.

## Indexing files

- **robots.txt** (site root):
  ```
  User-agent: *
  Allow: /
  Sitemap: <BASE_URL>/sitemap.xml
  ```
  For extension/CLI repos with no site: skip and say why.
- **sitemap.xml**: enumerate real pages from the built site output (never invented URLs); include
  `<lastmod>` from file mtimes; add a Pages deploy step that regenerates it from the build dir.
- **site.webmanifest**:
  ```json
  { "name": "<Project>", "short_name": "<Project>", "icons": [
      { "src": "/icon-192.png", "sizes": "192x192", "type": "image/png" },
      { "src": "/icon-512.png", "sizes": "512x512", "type": "image/png" }],
    "display": "standalone", "start_url": "/", "theme_color": "<accent>", "background_color": "<bg>" }
  ```
- GitHub Pages SEO: ensure Pages is public, add `<BASE_URL>` canonical everywhere, and note that
  GitHub Pages sends `X-Robots-Tag: noindex` only on private repos — public is indexable by default.

## Checklist to verify at the end

- [ ] Every HTML template has title/description/canonical/og/twitter
- [ ] og-image resolves at `<BASE_URL>/og-image.png` (200 OK after deploy)
- [ ] favicon renders in browser tab (test locally with built site)
- [ ] sitemap lists only real pages; robots.txt points at sitemap
- [ ] No placeholder text (`<Project>`, `<OWNER>` etc.) remains in committed files
