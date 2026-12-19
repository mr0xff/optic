moduledir = pkgdatadir / 'optic'

conf = configuration_data()
conf.set('PYTHON', python.find_installation('python3').full_path())
conf.set('VERSION', meson.project_version())
conf.set('APP_ID', application_id)
conf.set('localedir', localedir)
conf.set('pkgdatadir', pkgdatadir)

configure_file(
  input: 'optic.in',
  output: 'optic',
  configuration: conf,
  install: true,
  install_dir: get_option('bindir'),
  install_mode: 'r-xr-xr-x',
)

install_data(
  '__init__.py',
  'main.py',
  'window.py',
  'canvas.py',
  'loader.py',
  'exif.py',
  'folder.py',
  'selection.py',
  'ocr_overlay.py',
  install_dir: moduledir,
)

install_data(
  'ocr/__init__.py',
  'ocr/engine.py',
  'ocr/image.py',
  'ocr/service.py',
  'ocr/tesseract.py',
  'ocr/rapid.py',
  install_dir: moduledir / 'ocr',
)
