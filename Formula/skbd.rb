class Skbd < Formula
  desc "One board for the issues, tickets and PRs that make up a job"
  homepage "https://github.com/AgentEnder/skeinboard"
  url "https://github.com/AgentEnder/skeinboard.git", branch: "main"
  version "0.1.0"
  license "MIT"

  depends_on "rust" => :build
  depends_on macos: :monterey

  def install
    # The script builds the board and `skbd`, wraps them as an app and signs it.
    system "app/bundle"
    prefix.install "app/target/Skeinboard.app"
    bin.install_symlink prefix/"Skeinboard.app/Contents/MacOS/skbd"
    pkgshare.install "skills"
  end

  def caveats
    <<~EOS
      Open the board with:
        skbd ui

      The app is at:
        #{opt_prefix}/Skeinboard.app

      Link the Claude Code skills with:
        mkdir -p ~/.claude/skills
        ln -sfn #{opt_pkgshare}/skills/skeinboard ~/.claude/skills/skeinboard
        ln -sfn #{opt_pkgshare}/skills/work-assigned-issues ~/.claude/skills/work-assigned-issues

      The formula follows the main branch. Pick up new commits with:
        brew reinstall skbd
    EOS
  end

  test do
    assert_match "Skeinboard", shell_output("#{bin}/skbd help")
  end
end
