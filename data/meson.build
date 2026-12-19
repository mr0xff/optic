# Blueprint → .ui (os mesmos .ui servem Python e Rust)
# Saídas explícitas (e não `output: '.'`) para o Ninja recompilar quando um .blp muda.
blueprints = custom_target(
  'blueprints',
  input: files('ui/window.blp', 'ui/shortcuts.blp'),
  output: ['window.ui', 'shortcuts.ui'],
  command: [
    find_program('blueprint-compiler'),
    'batch-compile', '@OUTDIR@', '@CURRENT_SOURCE_DIR@' / 'ui', '@INPUT@',
  ],
)

gnome.compile_resources(
  'optic',
  'optic.gresource.xml',
  gresource_bundle: true,
  install: true,
  install_dir: pkgdatadir,
  dependencies: blueprints,
)

conf = configuration_data()
conf.set('APP_ID', application_id)
conf.set('VERSION', meson.project_version())

desktop_file = configure_file(
  input: 'io.github.USER.Optic.desktop.in',
  output: application_id + '.desktop',
  configuration: conf,
  install: true,
  install_dir: datadir / 'applications',
)

metainfo_file = configure_file(
  input: 'io.github.USER.Optic.metainfo.xml.in',
  output: application_id + '.metainfo.xml',
  configuration: conf,
  install: true,
  install_dir: datadir / 'metainfo',
)

install_data(
  'io.github.USER.Optic.gschema.xml',
  install_dir: datadir / 'glib-2.0' / 'schemas',
)

install_data(
  'icons/hicolor/scalable/apps/io.github.USER.Optic.svg',
  install_dir: datadir / 'icons' / 'hicolor' / 'scalable' / 'apps',
)

# Validações (Fase 5): meson test -C build
desktop_validate = find_program('desktop-file-validate', required: false)
if desktop_validate.found()
  test('validate-desktop', desktop_validate, args: [desktop_file])
endif

appstreamcli = find_program('appstreamcli', required: false)
if appstreamcli.found()
  test('validate-metainfo', appstreamcli, args: ['validate', '--no-net', '--explain', metainfo_file])
endif

compile_schemas = find_program('glib-compile-schemas', required: false)
if compile_schemas.found()
  test('validate-schema', compile_schemas, args: ['--strict', '--dry-run', meson.current_source_dir()])
endif
