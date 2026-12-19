# Testes da implementação Python; a Rust tem os seus (cargo-test, em rust/meson.build).
if get_option('impl') != 'python'
  subdir_done()
endif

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
