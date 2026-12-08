package dev.sargunv.domusd.data

import org.junit.Assert.assertEquals
import org.junit.Test

class ServerUrlTest {
  @Test
  fun `keeps explicit schemes and trims`() {
    assertEquals(
      "https://home.example.com/domusd",
      normalizeServerUrl("https://home.example.com/domusd/"),
    )
    assertEquals("http://home.example.com", normalizeServerUrl("http://home.example.com"))
    assertEquals("", normalizeServerUrl("  "))
  }

  @Test
  fun `bare LAN-only hosts get http`() {
    for (host in
      listOf(
        " domusd.local:8080/ ",
        "localhost:8080",
        "domusd:8080",
        "127.0.0.1",
        "10.0.2.2:8080",
        "172.20.1.5",
        "192.168.1.10/",
        "169.254.3.4",
        "[::1]:8080",
        "[fe80::1]",
        "[fd12:3456::1]:8080",
        "domusd.local.:8080",
        "[0:0:0:0:0:0:0:1]",
      )) {
      assertEquals(host, "http://", normalizeServerUrl(host).substringBefore("//") + "//")
    }
  }

  @Test
  fun `other bare hosts get https`() {
    for (host in
      listOf(
        "home.example.com",
        "8.8.8.8",
        "172.32.0.1",
        "134744072",
        "0x08080808",
        "[2001:db8::1]",
        "admin:secret@home.example.com",
      )) {
      assertEquals(host, "https://", normalizeServerUrl(host).substringBefore("//") + "//")
    }
  }
}
