#!/bin/sh
# Prints the Homebrew formula of a release, from its archives in a directory:
#
#   tools/release/formula.sh 0.0.1-alpha.20261220-abc1234 dist > ayu.rb
set -eu

version=$1
dir=$2
base="https://github.com/azihsoyn/ayu-lang/releases/download/v$version"

# The `url` and `sha256` lines of a target's archive.
archive() {
  file="ayu-$version-$1.tar.gz"
  if command -v sha256sum > /dev/null; then
    sha=$(sha256sum "$dir/$file")
  else
    sha=$(shasum -a 256 "$dir/$file")
  fi
  printf '      url "%s/%s"\n      sha256 "%s"\n' "$base" "$file" "${sha%% *}"
}

mac_arm=$(archive aarch64-apple-darwin)
linux_arm=$(archive aarch64-unknown-linux-gnu)
linux_intel=$(archive x86_64-unknown-linux-gnu)

cat << EOF
class Ayu < Formula
  desc "Programming language that says what a program does before it runs"
  homepage "https://ayu-lang.org"
  version "$version"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    depends_on arch: :arm64
    on_arm do
$mac_arm
    end
  end

  on_linux do
    on_arm do
$linux_arm
    end
    on_intel do
$linux_intel
    end
  end

  # ayu looks for ayu-runner beside itself (\`ayu build --exe\`).
  def install
    bin.install "ayu", "ayu-runner"
  end

  def caveats
    <<~TEXT
      \`ayu check --verify\` needs Z3: brew install z3
    TEXT
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/ayu version")
    (testpath/"a.ayu").write "pub fn main() with Stdio { print(\"hello\") }\n"
    assert_equal "hello\n", shell_output("#{bin}/ayu run a.ayu")
  end
end
EOF
