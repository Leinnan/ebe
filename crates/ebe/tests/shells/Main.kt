package dev.ebe.shellcore

fun main() {
    val failed = typesFixtureFailures()
    failed.forEach { println(it) }
    if (failed.isEmpty()) println("kotlin types ok")
}
