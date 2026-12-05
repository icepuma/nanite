class Nanite < Formula
  desc "Manage local repositories in an AI-first workspace"
  homepage "https://github.com/icepuma/nanite"
  license "MIT"

  depends_on "fzf"
  uses_from_macos "git"

  on_macos do
    on_arm do
      url "https://github.com/icepuma/nanite/releases/download/v0.2.3/nanite-v0.2.3-aarch64-apple-darwin.tar.gz"
      sha256 "40d98efffc8d1267e5cd00ed833b81233227d96fa3f6125b18e85cc95ed97bdc"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/icepuma/nanite/releases/download/v0.2.3/nanite-v0.2.3-aarch64-unknown-linux-musl.tar.gz"
      sha256 "b9e0f1e57ad65c84a049c9abfa6bd7b5657f64500150166fabbee2d2a5d1b260"
    end

    on_intel do
      url "https://github.com/icepuma/nanite/releases/download/v0.2.3/nanite-v0.2.3-x86_64-unknown-linux-musl.tar.gz"
      sha256 "b01d5380b879d97ee65260721d516b5e896ad18ed2e50e42bbc0bcf6dc79867b"
    end
  end

  def install
    bin.install "nanite"
    doc.install "README.md"
  end

  test do
    assert_match "nanite #{version}", shell_output("#{bin}/nanite --version")
  end
end
