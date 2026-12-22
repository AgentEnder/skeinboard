# Written by release/formula for each release.
class Skbd < Formula
  desc "One board for the issues, tickets and PRs that make up a job"
  homepage "https://github.com/AgentEnder/skeinboard"
  version "0.1.0"
  license "MIT"

  depends_on macos: :monterey

  on_macos do
    on_arm do
      url "https://github.com/AgentEnder/skeinboard/releases/download/v0.1.0/skeinboard-aarch64-apple-darwin.tar.gz"
      sha256 "6154489dbfd041484c14f154e85c2c4509e18a46593820456f599e2f79c0d6a8"
    end
    on_intel do
      url "https://github.com/AgentEnder/skeinboard/releases/download/v0.1.0/skeinboard-x86_64-apple-darwin.tar.gz"
      sha256 "0f4fedc797e1608d610cf191696db2bdc7b6732505df7156b71b7480095aaee2"
    end
  end

  def install
    prefix.install "Skeinboard.app", "licenses"
    bin.install_symlink prefix/"Skeinboard.app/Contents/MacOS/skbd"
  end

  def caveats
    <<~EOS
      Open the board with:
        skbd ui

      The app is at:
        #{opt_prefix}/Skeinboard.app

      Teach your agents the board with:
        npx skills add AgentEnder/skeinboard --skill skeinboard -g
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/skbd --version")
  end
end
