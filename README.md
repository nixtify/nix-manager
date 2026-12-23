<p align="center"><img src="data/io.github.nixtify.nix_manager.svg" width="96" alt=""></p>
<h1 align="center">nix-manager</h1>
<p align="center">Updates, generations and storage of NixOS at a glance.</p>

## Install

```bash
nix profile add github:nixtify/nix-manager
```

<details>
<summary>NixOS or Home Manager configuration</summary>

```nix
{
  inputs.nix-manager = {
    url = "github:nixtify/nix-manager";
    inputs.nixpkgs.follows = "nixpkgs"; # share packages with the rest of the system
  };
}
```

Import `inputs.nix-manager.nixosModules.default` or `inputs.nix-manager.homeModules.default`, then:

```nix
programs.nix-manager.enable = true;
```

</details>

## License

[MIT](LICENSE)
