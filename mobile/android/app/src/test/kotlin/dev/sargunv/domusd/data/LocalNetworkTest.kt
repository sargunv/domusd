package dev.sargunv.domusd.data

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test

class LocalNetworkTest {
  @Test
  fun `private, link-local and mdns hosts are local`() = runBlocking {
    for (url in
      listOf(
        "http://192.168.1.20:8080",
        "http://10.0.2.2:8080",
        "http://172.16.0.5",
        "http://169.254.1.1",
        "http://[fe80::1]:8080",
        "http://[fd12:3456::1]",
        "http://domusd.local:8080",
      )) {
      assertEquals(url, true, LocalNetwork.isLocal(url))
    }
  }

  @Test
  fun `loopback and public addresses are not`() = runBlocking {
    for (url in listOf("http://127.0.0.1:8080", "http://[::1]", "https://8.8.8.8")) {
      assertEquals(url, false, LocalNetwork.isLocal(url))
    }
  }
}
