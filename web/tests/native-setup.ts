import { X509Certificate } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { nativeContext } from './native-context'
import { browserHome } from './native-tls'

/** Discovery is pure; real execution validates the fixture before any browser can launch. */
export default function setup() {
  const context = nativeContext()
  if (process.env.NODE_TLS_REJECT_UNAUTHORIZED === '0') {
    throw new Error('Native acceptance requires TLS certificate verification')
  }
  if (process.env.NODE_EXTRA_CA_CERTS !== context.caFile) {
    throw new Error('Start the browser runner with NODE_EXTRA_CA_CERTS pointing to the fixture CA')
  }
  let ca: X509Certificate
  try {
    ca = new X509Certificate(readFileSync(context.caFile))
  } catch {
    // Certificate parser errors must not expose private fixture contents.
    throw new Error('Native fixture CA must contain a valid certificate')
  }
  if (
    !ca.ca ||
    !ca.verify(ca.publicKey) ||
    Date.now() < Date.parse(ca.validFrom) ||
    Date.now() >= Date.parse(ca.validTo)
  ) {
    throw new Error('Native fixture CA must be a currently valid self-signed CA')
  }
  // Playwright workers inherit setup's environment; Chromium inherits the private NSS HOME.
  process.env.HOME = browserHome()
}
