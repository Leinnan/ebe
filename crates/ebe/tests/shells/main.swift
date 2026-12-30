let failed = typesFixtureFailures()
failed.forEach { print($0) }
let core = try TypesCore()
if failed.isEmpty && core.view.value == 0 { print("swift types ok") }
