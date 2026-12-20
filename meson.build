project(
  'optic',
  version: '0.1.0',
  meson_version: '>= 1.0.0',
  default_options: ['warning_level=2', 'werror=false'],
)

gnome = import('gnome')

# Se o ID mudar, atualizar também o prefixo em data/optic.gresource.xml, o nome
# e o id de data/*.gschema.xml e o caminho do template em rust/src/window.rs.
application_id = 'io.github.mr0xff.Optic'

prefix = get_option('prefix')
datadir = prefix / get_option('datadir')
localedir = prefix / get_option('localedir')
pkgdatadir = datadir / meson.project_name()

subdir('data')
subdir('rust')

# Graph simulada do OneDrive (tests/cloud): testes do próprio simulador, sem Docker.
test(
  'graph-mock',
  find_program('python3'),
  args: ['-m', 'unittest', '-q', 'test_graph_mock'],
  workdir: meson.project_source_root() / 'tests' / 'cloud' / 'graph-mock',
  env: ['PYTHONDONTWRITEBYTECODE=1'],
  timeout: 120,
)

gnome.post_install(
  glib_compile_schemas: true,
  gtk_update_icon_cache: true,
  update_desktop_database: true,
)
