// Builds Paralog.app for macOS: the release binary, its icon drawn from assets/app-icon.svg,
// the licenses of the material it includes from others, and the description the system reads.
// Run with `node scripts/bundle.ts`.

import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const identifier = 'hk.kirk.paralog'
const name = 'Paralog'

function run(program: string, args: string[], quiet = false): void {
  execFileSync(program, args, {
    cwd: root,
    stdio: quiet ? ['ignore', 'ignore', 'inherit'] : 'inherit',
  })
}

function read(program: string, args: string[]): string {
  return execFileSync(program, args, { cwd: root, encoding: 'utf8' })
}

interface Metadata {
  packages: Array<{ name: string, version: string }>
  target_directory: string
}

const metadata = JSON.parse(
  read('cargo', ['metadata', '--no-deps', '--format-version', '1']),
) as Metadata
const paralog = metadata.packages.find(found => found.name === 'paralog')
if (paralog === undefined) {
  throw new Error('the workspace has no paralog package')
}
const version = paralog.version
const release = join(metadata.target_directory, 'release')

run('cargo', ['build', '--release', '--bin', 'paralog'])

const bundle = join(release, 'bundle', 'macos', `${name}.app`)
const contents = join(bundle, 'Contents')
rmSync(bundle, { recursive: true, force: true })
mkdirSync(join(contents, 'MacOS'), { recursive: true })
mkdirSync(join(contents, 'Resources'), { recursive: true })
copyFileSync(join(release, 'paralog'), join(contents, 'MacOS', name))
copyFileSync(
  join(root, 'THIRD-PARTY-NOTICES.txt'),
  join(contents, 'Resources', 'THIRD-PARTY-NOTICES.txt'),
)

// The icon at every size the system asks for, scaled down from one drawing of 1024 pixels.
const work = mkdtempSync(join(tmpdir(), 'paralog-icon-'))
const drawing = join(work, 'icon.png')
run('cargo', ['run', '--release', '--example', 'app_icon', '--', drawing])
const iconset = join(work, 'AppIcon.iconset')
mkdirSync(iconset)
for (const points of [16, 32, 128, 256, 512]) {
  for (const scale of [1, 2]) {
    const pixels = String(points * scale)
    const file = scale === 1 ? `icon_${points}x${points}.png` : `icon_${points}x${points}@2x.png`
    run('sips', ['-z', pixels, pixels, drawing, '--out', join(iconset, file)], true)
  }
}
run('iconutil', ['--convert', 'icns', '--output', join(contents, 'Resources', 'AppIcon.icns'), iconset])
rmSync(work, { recursive: true, force: true })

writeFileSync(join(contents, 'Info.plist'), `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>${name}</string>
  <key>CFBundleExecutable</key>
  <string>${name}</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>${identifier}</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleLocalizations</key>
  <array>
    <string>en</string>
    <string>zh_CN</string>
  </array>
  <key>CFBundleName</key>
  <string>${name}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${version}</string>
  <key>CFBundleVersion</key>
  <string>${version}</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSHumanReadableCopyright</key>
  <string>© 2026 Kirk Lin</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
`)

run('codesign', ['--force', '--sign', '-', bundle])
console.log(bundle)
