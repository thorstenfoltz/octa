# My IP address

A database server or a bucket often lets in only the addresses on its
firewall list. To get onto that list you need the address the server sees
you at. **Help > My IP address...** shows it, and so does the **My IP
address...** button beside **Test connection** in the database and cloud
connection forms.

The window has four rows:

- **Internet IPv4** and **Internet IPv6**: the addresses servers on the
  internet see this computer at. This is the one a firewall rule needs.
- **This computer IPv4** and **This computer IPv6**: the addresses this
  computer has on its own network, the one it uses on its way out. A server
  in the same office or the same cloud network sees this one instead.

Each row has a **Copy** button. A row reads **None** when there is no such
address, for example when your network has no IPv6. It reads **Could not
ask** when you have such a connection but no server answered. The reason is
below the rows, and **Ask again** tries once more.

## Where the internet address comes from

A router between you and the internet hides the internet address from this
computer, so Octa has to ask a server out there. It asks the service
ipify.org, over IPv4 and over IPv6, when the window opens and when you click
**Ask again**, never otherwise. `api64.ipify.org` is asked first. If it does not
answer, `api.ipify.org` (IPv4) or `api6.ipify.org` (IPv6) is next, then the
first one again, 5 seconds each at most. The request carries Octa's version and
nothing else. This computer's own addresses are read locally, and nothing is
sent for them.

## When the address is not the one the server sees

- **VPN or proxy.** Behind a VPN or a proxy the server sees the VPN's or the
  proxy's address. With the VPN on, the window shows that address, which is
  usually what you want. Switch the VPN off and the address changes.
- **SSH jump host.** A connection that goes through an SSH jump host reaches
  the database from the jump host, so the firewall has to let in the jump
  host's address, not yours.
- **IPv6 addresses change.** Many computers pick a new IPv6 address about
  once a day for privacy. A firewall rule for IPv6 therefore often names the
  network (for example the first 64 bits, written `/64`) rather than one
  address.
- **Home and mobile connections.** Many providers hand out a new IPv4
  address now and then, for example when the router restarts.
