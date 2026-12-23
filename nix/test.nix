# A computer of its own on which the helper really switches, goes back and removes generations.
{ self, pkgs }:
pkgs.testers.runNixOSTest {
  name = "nix-manager";

  nodes.machine =
    { ... }:
    {
      imports = [ self.nixosModules.default ];
      programs.nix-manager = {
        enable = true;
        afterUpdate = "touch /root/after-update";
      };
      users.users = {
        alice.isNormalUser = true;
        bob.isNormalUser = true;
      };
      # The disk of the test has no place for one.
      boot.loader.grub.enable = false;
      # Stands for the password, which nobody can type here.
      security.polkit.extraConfig = ''
        polkit.addRule(function (action, subject) {
          if (action.id.indexOf("io.github.nixtify.nix-manager.") === 0 && subject.user === "alice") {
            return polkit.Result.YES;
          }
        });
      '';
      specialisation.other.configuration.environment.etc."other".text = "yes";
    };

  testScript =
    { nodes, ... }:
    ''
      helper = "${nodes.machine.programs.nix-manager.package}/lib/nix-manager/helper"

      def ask(words, user="alice"):
          return f"su - {user} -c '/run/wrappers/bin/pkexec {helper} {words}' 2>&1"

      def refused(words, reason, user="alice"):
          output = machine.fail(ask(words, user))
          assert reason in output, output

      def running():
          return machine.succeed("readlink -f /run/current-system").strip()

      machine.wait_for_unit("multi-user.target")
      first = running()
      other = machine.succeed("readlink -f /run/current-system/specialisation/other").strip()

      with subtest("Only who is allowed to"):
          refused(f"activate {other} switch", "Error creating textual authentication agent", "bob")
          assert "needs admin rights" in machine.fail(f"su - alice -c '{helper} activate {other} switch' 2>&1")
          assert running() == first

      with subtest("Only real systems"):
          refused("activate /etc switch", "is not a system")
          refused("activate /nix/store switch", "is not a system")
          refused("splash zoot", "cannot change its boot splash")

      with subtest("Switch"):
          machine.succeed(ask(f"activate {first} switch"))
          print(machine.succeed(ask(f"activate {other} switch")))
          assert running() == other
          machine.succeed("test -e /etc/other -a -e /root/after-update")
          machine.succeed("test $(readlink /nix/var/nix/profiles/system) = system-2-link")

      with subtest("Go back"):
          machine.succeed(ask("generation 1 switch"))
          assert running() == first
          machine.fail("test -e /etc/other")

      with subtest("A switch goes on when nobody listens"):
          machine.execute(ask(f"activate {other} switch") + " | head -n 1")
          machine.wait_until_succeeds(f"test $(readlink -f /run/current-system) = {other}")
          machine.wait_until_succeeds("test -e /etc/other")

      with subtest("Remove generations"):
          # 3 becomes the same system as 1, which the computer started with.
          machine.succeed(ask(f"activate {first} switch"))
          refused("clean 3", "is in use")
          refused("clean 1 3", "is in use")
          refused("clean 7", "There is no generation 7")
          machine.succeed(ask("clean 1 2"))
          left = machine.succeed("ls /nix/var/nix/profiles | grep system-").split()
          assert left == ["system-3-link"], left
    '';
}
