{
  lib,
  rustPlatform,
  makeWrapper,
  pkg-config,
  wrapGAppsHook4,
  gtk4,
  gtk4-layer-shell,
  gitMinimal,
  # Without the window, only `nix-manager-tui` is left, and nothing of GTK.
  withWindow ? true,
}:
let
  manifest = (lib.importTOML ../Cargo.toml).package;
  # What is there comes first. A desktop that starts the program for a notification may know none of these folders, and
  # not everybody has Git.
  path = "--suffix PATH : /run/wrappers/bin:/run/current-system/sw/bin:${lib.makeBinPath [ gitMinimal ]}";
in
rustPlatform.buildRustPackage {
  pname = if withWindow then manifest.name else "${manifest.name}-tui";
  inherit (manifest) version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.lock
      ../Cargo.toml
      (lib.fileset.fileFilter (file: !file.hasExt "png") ../data)
      ../noctalia
      ../src
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;

  # Where the program finds the part that runs as root. Polkit only knows it by this path.
  env.NIX_MANAGER_HELPER_PATH = "${placeholder "out"}/lib/nix-manager/helper";

  buildNoDefaultFeatures = !withWindow;
  buildFeatures = lib.optional (!withWindow) "terminal";

  nativeBuildInputs = [
    makeWrapper
  ]
  ++ lib.optionals withWindow [
    pkg-config
    wrapGAppsHook4
  ];
  buildInputs = lib.optionals withWindow [
    gtk4
    gtk4-layer-shell
  ];
  nativeCheckInputs = [ gitMinimal ];

  # The terminal needs nothing of GTK, so each program is wrapped on its own.
  dontWrapGApps = true;
  postFixup = ''
    wrapProgram $out/bin/nix-manager-tui ${path}
  ''
  + lib.optionalString withWindow ''
    wrapProgram $out/bin/nix-manager "''${gappsWrapperArgs[@]}" ${path}
  '';

  postInstall = ''
    id=io.github.nixtify.nix_manager
    # Outside of bin, so that it is no command and is not wrapped with the environment of the user.
    install -Dm755 $out/bin/nix-manager-helper $NIX_MANAGER_HELPER_PATH
    rm $out/bin/nix-manager-helper
    mkdir -p $out/share/polkit-1/actions
    substitute data/$id.policy.in $out/share/polkit-1/actions/$id.policy \
      --subst-var-by helper $NIX_MANAGER_HELPER_PATH
  ''
  + lib.optionalString withWindow ''
    install -Dm644 data/$id.desktop -t $out/share/applications
    install -Dm644 data/$id.svg -t $out/share/icons/hicolor/scalable/apps
    install -Dm644 data/$id.metainfo.xml -t $out/share/metainfo
    mkdir -p $out/share/dbus-1/services
    substitute data/$id.service.in $out/share/dbus-1/services/$id.service \
      --subst-var-by program $out/bin/nix-manager

    # Noctalia finds it once it is linked into its folder of plugins.
    mkdir -p $out/share/noctalia/plugins
    cp -r noctalia/nix-manager $out/share/noctalia/plugins/
  '';

  meta = {
    inherit (manifest) description;
    homepage = manifest.repository;
    license = lib.licenses.mit;
    mainProgram = if withWindow then "nix-manager" else "nix-manager-tui";
    platforms = lib.platforms.linux;
  };
}
