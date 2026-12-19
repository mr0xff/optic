project(
  'optic',
  version: '0.1.0',
  meson_version: '>= 1.0.0',
  default_options: ['warning_level=2', 'werror=false'],
)

gnome = import('gnome')
python = import('python')

# ID da aplicação: decisão em aberto (ver CLAUDE.md). Se mudar, atualizar também
# o prefixo em data/optic.gresource.xml, o nome e o id de data/*.gschema.xml
# e o caminho do template em src/window.py.
application_id = 'io.github.mr0xff.Optic'

prefix = get_option('prefix')
bindir = prefix / get_option('bindir')
datadir = prefix / get_option('datadir')
localedir = prefix / get_option('localedir')
pkgdatadir = datadir / meson.project_name()

subdir('data')

if get_option('impl') == 'python'
  subdir('src')
else
  subdir('rust')
endif

subdir('tests')

gnome.post_install(
  glib_compile_schemas: true,
  gtk_update_icon_cache: true,
  update_desktop_database: true,
)
