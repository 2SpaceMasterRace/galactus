{
  description = "Galactus: clean, filter, deduplicate, and pack text data at very large scale";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          galactus = pkgs.rustPlatform.buildRustPackage {
            pname = "galactus-cli";
            version = "0.1.1"; # x-release-please-version

            src = ./.;
            cargoRoot = "crates/galactus-cli";
            cargoLock.lockFile = ./Cargo.lock;

            meta = with pkgs.lib; {
              description = "Standalone Galactus data pipeline commands";
              homepage = "https://github.com/2SpaceMasterRace/galactus";
              license = licenses.mit;
              mainProgram = "galactus";
              platforms = platforms.unix;
            };
          };
          default = self.packages.${system}.galactus;
        }
      );

      apps = forAllSystems (
        system:
        {
          galactus = {
            type = "app";
            program = "${self.packages.${system}.galactus}/bin/galactus";
          };
          default = self.apps.${system}.galactus;
        }
      );
    };
}
