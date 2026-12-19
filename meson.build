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

gnome.post_install(
  glib_compile_schemas: true,
  gtk_update_icon_cache: true,
  update_desktop_database: true,
)
