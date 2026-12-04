class Nanite < Formula
  desc "Manage local repositories in an AI-first workspace"
  homepage "https://github.com/icepuma/nanite"
  license "MIT"

  depends_on "fzf"
  uses_from_macos "git"

  on_macos do
    on_arm do
      url "https://github.com/icepuma/nanite/releases/download/v0.2.1/nanite-v0.2.1-aarch64-apple-darwin.tar.gz"
      sha256 "10368fb7b6e03b9b6da28b11591392620bbbb136ede46f3ac19750f2677116d2"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/icepuma/nanite/releases/download/v0.2.1/nanite-v0.2.1-aarch64-unknown-linux-musl.tar.gz"
      sha256 "66ca46f0dc50b2a0c3cb3f91c79f5323242fc4dc14d69201c47ea06800172f7f"
    end

    on_intel do
      url "https://github.com/icepuma/nanite/releases/download/v0.2.1/nanite-v0.2.1-x86_64-unknown-linux-musl.tar.gz"
      sha256 "5c98804b4a51a95740d21331b7d976b9c2d3eddd821259e4ac5adcc23e0a289a"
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
