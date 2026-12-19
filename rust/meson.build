# Meson a chamar o Cargo (padrão das apps GNOME em Rust).
cargo = find_program('cargo')

cargo_options = [
  '--manifest-path', meson.current_source_dir() / 'Cargo.toml',
  '--target-dir', meson.current_build_dir() / 'target',
]

# Só os tipos debug* compilam sem otimizações; 'plain' (o do debhelper) usa --release.
if get_option('buildtype').startswith('debug')
  rust_target = 'debug'
else
  cargo_options += ['--release']
  rust_target = 'release'
endif

# `meson dist` inclui as crates (rust/vendor) para compilar sem rede.
meson.add_dist_script(meson.project_source_root() / 'build-aux' / 'dist-vendor.sh')

cargo_env = ['PKGDATADIR=' + pkgdatadir, 'APP_ID=' + application_id]

custom_target(
  'cargo-build',
  build_by_default: true,
  build_always_stale: true,
  output: meson.project_name(),
  console: true,
  install: true,
  install_dir: get_option('bindir'),
  command: [
    'env', cargo_env,
    cargo, 'build', cargo_options,
    '&&',
    'cp', meson.current_build_dir() / 'target' / rust_target / meson.project_name(), '@OUTPUT@',
  ],
)

# Testes unitários e as fixtures partilhadas (tests/fixtures) contra o motor Rust.
test(
  'cargo-test',
  cargo,
  args: ['test', cargo_options],
  env: cargo_env,
  timeout: 600,
  is_parallel: false,
)
