#!/usr/bin/env bash
# Writes the 「下载地址」 section of a release's notes from the files actually
# attached to it, replacing the section a previous run wrote. linux-deb.yml,
# linux-release.yml, and windows-release.yml all call this after uploading,
# serialized by a shared concurrency group so the latest run sees every file.
#
# Usage: release-downloads.sh <tag>   (needs GH_TOKEN and GITHUB_REPOSITORY)
set -euo pipefail

tag=$1
repo=${GITHUB_REPOSITORY:?}
base="https://github.com/${repo}/releases/download/${tag}"
begin='<!-- downloads:begin -->'
end='<!-- downloads:end -->'

assets=$(gh release view "$tag" -R "$repo" --json assets --jq '.assets[].name')
pick() { grep -E -e "$1" <<<"$assets" | head -n1 || true; }
win_exe=$(pick '-windows-.*\.exe$')
win_sum=$(pick '-windows-.*\.exe\.sha256$')
deb=$(pick '_amd64\.deb$')
deb_arm=$(pick '_arm64\.deb$')
archive=$(pick '-x86_64-linux\.tar\.zst$')
sum=$(pick '-x86_64-linux\.tar\.zst\.sha256$')
binary=$(pick '^OpenUUYC$')

win_lines=()
if [ -n "$win_exe" ]; then
  line="- 单文件自解压程序（x86_64）：[EXE](${base}/${win_exe})"
  [ -n "$win_sum" ] && line+=" | [SHA256](${base}/${win_sum})"
  win_lines+=("$line")
fi

linux_lines=()
links=()
[ -n "$deb" ] && links+=("[64 位](${base}/${deb})")
[ -n "$deb_arm" ] && links+=("[ARM64](${base}/${deb_arm})")
if [ ${#links[@]} -gt 0 ]; then
  line="- DEB（Debian / Ubuntu 22.04 及以上）："
  for i in "${!links[@]}"; do
    [ "$i" -gt 0 ] && line+=" | "
    line+="${links[$i]}"
  done
  linux_lines+=("$line")
fi
if [ -n "$archive" ]; then
  line="- 压缩包（Arch 等其他发行版，含虚拟屏辅助程序、桌面入口与 systemd 单元）：[64 位](${base}/${archive})"
  [ -n "$sum" ] && line+=" | [SHA256](${base}/${sum})"
  linux_lines+=("$line")
fi
[ -n "$binary" ] && linux_lines+=("- 单文件程序：[64 位](${base}/${binary})")

if [ ${#win_lines[@]} -eq 0 ] && [ ${#linux_lines[@]} -eq 0 ]; then
  echo "no release packages attached to ${tag} yet"
  exit 0
fi

section_lines=("$begin" '## 下载地址')
if [ ${#win_lines[@]} -gt 0 ]; then
  section_lines+=('' '**Windows：**' '' "${win_lines[@]}")
fi
if [ ${#linux_lines[@]} -gt 0 ]; then
  section_lines+=('' '**Linux：**' '' "${linux_lines[@]}")
fi
section_lines+=("$end")
section=$(printf '%s\n' "${section_lines[@]}")

notes=$(gh release view "$tag" -R "$repo" --json body --jq .body)
# Drop the section a previous run wrote, then append the current one.
notes=$(awk -v b="$begin" -v e="$end" '
  $0 == b { skip = 1; next }
  $0 == e { skip = 0; next }
  !skip' <<<"$notes")
notes=$(printf '%s\n' "$notes" | sed -e :a -e '/^\n*$/{$d;N;ba' -e '}')

file=$(mktemp)
printf '%s\n\n%s\n' "$notes" "$section" > "$file"
gh release edit "$tag" -R "$repo" --notes-file "$file"
rm -f "$file"
echo "wrote the download links for ${tag}:"
printf '%s\n' "${win_lines[@]}" "${linux_lines[@]}"
