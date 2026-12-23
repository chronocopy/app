#!/usr/bin/env bash
# Prints the Homebrew formula of one release. The release workflow writes it into
# chronocopy/homebrew-tap, so change the formula here, not there.
set -euo pipefail

version=${1:?usage: brew-formula.sh <version> <sha256>}
sha256=${2:?usage: brew-formula.sh <version> <sha256>}
if ! [[ $sha256 =~ ^[0-9a-f]{64}$ ]]; then
  echo "not a sha256 checksum: $sha256" >&2
  exit 1
fi

cat <<RUBY
class Chronocopy < Formula
  desc "Back up folders to a NAS share with dated snapshots"
  homepage "https://github.com/chronocopy/app"
  url "https://github.com/chronocopy/app/releases/download/v$version/chronocopy-$version-macos-arm64.tar.gz"
  sha256 "$sha256"
  license "MIT"

  depends_on arch: :arm64
  depends_on :macos

  def install
    bin.install "chronocopy"
    generate_completions_from_executable(bin/"chronocopy", "completions")
  end

  def caveats
    <<~EOS
      If you use scheduled backups, run \`chronocopy schedule install\` again after each
      upgrade, with the same options as before.
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/chronocopy --version")
  end
end
RUBY
