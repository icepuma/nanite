class Nanite < Formula
  desc "Manage local repositories in an AI-first workspace"
  homepage "https://github.com/icepuma/nanite"
  license "MIT"

  depends_on "fzf"
  uses_from_macos "git"

  on_macos do
    on_arm do
      url "https://github.com/icepuma/nanite/releases/download/v0.2.2/nanite-v0.2.2-aarch64-apple-darwin.tar.gz"
      sha256 "43e28a7c535849bf44447077c8a1e125bd32ffabcf33e488104aa45507e8bfc4"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/icepuma/nanite/releases/download/v0.2.2/nanite-v0.2.2-aarch64-unknown-linux-musl.tar.gz"
      sha256 "06f3c63f6b965f49f20235ff68dbafe93269dbcdaf4a17778706857c38cd9062"
    end

    on_intel do
      url "https://github.com/icepuma/nanite/releases/download/v0.2.2/nanite-v0.2.2-x86_64-unknown-linux-musl.tar.gz"
      sha256 "2129a41f1501fab5b340da4618a87633b6543a8077cc0f1a5f63d84ecfef748a"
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
