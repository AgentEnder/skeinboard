# Written by release/formula for each release.
class Skbd < Formula
  desc "One board for the issues, tickets and PRs that make up a job"
  homepage "https://github.com/AgentEnder/skeinboard"
  version "0.2.0"
  license "MIT"

  depends_on macos: :monterey

  on_macos do
    on_arm do
      url "https://github.com/AgentEnder/skeinboard/releases/download/v0.2.0/skeinboard-aarch64-apple-darwin.tar.gz"
      sha256 "82134c46e6a59addd36bf99051d1750a11bd9b9ae24908b365afb784632473cd"
    end
    on_intel do
      url "https://github.com/AgentEnder/skeinboard/releases/download/v0.2.0/skeinboard-x86_64-apple-darwin.tar.gz"
      sha256 "08182ff5262850c1c1b6627d36a82ffca27b14a4f567d8d78a19b4fe8a5a094b"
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
