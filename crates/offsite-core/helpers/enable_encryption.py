"""Fallback helper: turns on iPhone backup encryption through pymobiledevice3.

The password arrives on stdin, because pymobiledevice3's own command line
takes it as an argument, where other programs on the Mac could see it.
Arguments: <device identifier> <working folder>
"""

import asyncio
import sys

from pymobiledevice3.lockdown import create_using_usbmux
from pymobiledevice3.services.mobilebackup2 import Mobilebackup2Service


async def go() -> None:
    password = sys.stdin.readline().rstrip("\n")
    lockdown = await create_using_usbmux(serial=sys.argv[1])
    async with Mobilebackup2Service(lockdown) as service:
        await service.change_password(sys.argv[2], new=password)


asyncio.run(go())
