test(
  'ocr-engine',
  python.find_installation('python3'),
  args: ['-m', 'unittest', '-v', 'test_ocr_engine'],
  workdir: meson.current_source_dir(),
  env: ['PYTHONPATH=' + meson.project_source_root()],
  timeout: 120,
)
