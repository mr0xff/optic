python3 = python.find_installation('python3')

foreach name : ['test_viewer', 'test_selection', 'test_ocr_engine']
  test(
    name.substring(5).replace('_', '-'),
    python3,
    args: ['-m', 'unittest', '-v', 'tests.' + name],
    workdir: meson.project_source_root(),
    timeout: 120,
  )
endforeach
