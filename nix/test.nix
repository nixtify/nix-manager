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
        # Types the password.
        carol = {
          isNormalUser = true;
          extraGroups = [ "wheel" ];
          password = "secret";
        };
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
      # Takes long enough to end the session in the middle of a switch.
      systemd.services.slow = {
        wantedBy = [ "multi-user.target" ];
        serviceConfig = {
          ExecStart = "${pkgs.coreutils}/bin/sleep infinity";
          ExecStop = "${pkgs.coreutils}/bin/sleep 15";
        };
        environment.VERSION = "1";
      };
      specialisation = {
        other.configuration.environment.etc."other".text = "yes";
        slow.configuration.systemd.services.slow.environment.VERSION = pkgs.lib.mkForce "2";
      };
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
          # Everybody can add something to the store that leads out of it again.
          machine.succeed("mkdir -p /tmp/fake/bin; cp -L /run/current-system/bin/switch-to-configuration /tmp/own")
          machine.succeed("ln -s /tmp/own /tmp/fake/bin/switch-to-configuration")
          fake = machine.succeed("su - alice -c 'nix-store --add /tmp/fake'").strip()
          refused(f"activate {fake} switch", "is not a system")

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

      with subtest("In a terminal, without a desktop"):
          def see(text):
              machine.wait_until_tty_matches("1", text)

          def press(*keys):
              for key in keys:
                  machine.send_key(key)
                  machine.sleep(1)

          # On a slow computer, the driver of the screen comes after the first question and wipes it away.
          press("ret")
          see("login: ")
          machine.send_chars("carol\n")
          see("Password: ")
          machine.send_chars("secret\n")
          see(r"carol@.*\$")
          # There is nothing that can show the window.
          machine.send_chars("nix-manager\n")
          see("4 Generations")
          press("4")
          see("running")
          press("ret")
          see("Switch to it now")
          press("ret")
          # What was asked before is still there, above the question.
          question = "asks for the password.*Password: .*"
          see(f"(?s){question}")
          press("ctrl-c")
          see("The password was not given")
          press("ret")
          see(f"(?s)({question}){{2}}")
          machine.send_chars("wrong\n")
          see("The system said no")
          assert running() == first
          press("ret")
          see(f"(?s)({question}){{3}}")
          machine.send_chars("secret\n")
          see("Your new system is running")
          assert running() == other
          # Some systems have no pkexec.
          machine.succeed("mv /run/wrappers/bin/pkexec /run/wrappers/bin/away")
          press("esc", "4", "down", "ret", "ret")
          see("password for carol")
          machine.send_chars("secret\n")
          see("Your new system is running")
          assert running() == first
          # The switch has made it again.
          machine.succeed("test -e /run/wrappers/bin/pkexec")
          press("esc", "q")
          machine.send_chars("exit\n")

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

      with subtest("A switch goes on when the session ends"):
          slow = machine.succeed(f"readlink -f {first}/specialisation/slow").strip()
          machine.succeed("rm /root/after-update; systemctl start user@1000.service")
          words = f"/run/wrappers/bin/pkexec {helper} activate {slow} switch"
          machine.succeed(f"systemd-run --user -M alice@ --collect {words}")
          machine.wait_until_succeeds("systemctl show -p ActiveState slow | grep deactivating")
          machine.succeed("systemctl stop user@1000.service")
          machine.wait_until_succeeds("test -e /root/after-update")
          assert running() == slow
          machine.succeed("systemctl is-active slow")

      with subtest("Nothing changes while another switch is running"):
          before = machine.succeed("ls -l /nix/var/nix/profiles; rm /root/after-update")
          machine.succeed("systemd-run --unit=another flock /run/nixos/switch-to-configuration.lock ${pkgs.coreutils}/bin/sleep 600")
          machine.wait_until_fails("flock -n /run/nixos/switch-to-configuration.lock true")
          for words in [f"activate {first} switch", "generation 3 switch"]:
              refused(words, "Another switch is running")
          assert machine.succeed("ls -l /nix/var/nix/profiles") == before
          machine.fail("test -e /root/after-update")
          machine.succeed("systemctl stop another")
    '';
}
