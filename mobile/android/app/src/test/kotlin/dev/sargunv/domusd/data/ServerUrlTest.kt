package dev.sargunv.domusd.data

import org.junit.Assert.assertEquals
import org.junit.Test

class ServerUrlTest {
  @Test
  fun `adds http for bare hosts and trims slashes`() {
    assertEquals("http://domusd.local:8080", normalizeServerUrl(" domusd.local:8080/ "))
    assertEquals(
      "https://home.example.com/domusd",
      normalizeServerUrl("https://home.example.com/domusd/"),
    )
    assertEquals("", normalizeServerUrl("  "))
  }
}
