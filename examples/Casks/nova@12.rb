# Pinned to 12.4 with `heimr cask pin`; the official nova cask follows newer releases.
cask "nova@12" do
  version "12.4"
  sha256 :no_check

  url "https://download.panic.com/nova/Nova%20#{version}.zip"
  name "Nova"
  desc "Native code editor"
  homepage "https://nova.app/"

  conflicts_with cask: "nova"

  livecheck do
    skip "pinned to 12.4"
  end

  app "Nova.app"
end
