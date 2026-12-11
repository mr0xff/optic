# Meson a chamar o Cargo (padrão das apps GNOME em Rust).
cargo = find_program('cargo')

cargo_options = [
  '--manifest-path', meson.current_source_dir() / 'Cargo.toml',
  '--target-dir', meson.current_build_dir() / 'target',
]

if get_option('buildtype') == 'release'
  cargo_options += ['--release']
  rust_target = 'release'
else
  rust_target = 'debug'
endif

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
