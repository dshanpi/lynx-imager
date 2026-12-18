"""Paired RK3576 transport for the LYNX AB1 engineering client."""
import base64, hashlib, http.client, json, re, secrets, ssl, time
from pathlib import Path
from serial import Serial
from serial.tools.list_ports import comports

def require(ok,msg):
    if not ok:
        raise RuntimeError(msg)

def sha(b):
    return hashlib.sha256(b).hexdigest()

DEST='/tmp/a1-upgrade/candidate.a1up'
def devices():
    return {p.device:p for p in comports()}

class Board:
    def __init__(self,pair,grant=None):
        self.pair=pair
        self.port=pair['serial']
        self.grant=grant
        self.pending=None
        self.check_usb()
        self.s=Serial(self.port,1500000,timeout=.08)
        self.s.write(b'\r')
        require(b'root@dshanpiwrt' in self.s.read_until(b'root@dshanpiwrt',1024) or
                b'root@dshanpiwrt' in self.s.read(2048),'serial shell unavailable')

    def check_usb(self):
        found=[p for p in devices().values() if p.hwid==self.pair['adapter']]
        require(sum(p.device==self.port for p in found)==1 and
                self.pair['adapter'] not in ('', 'n/a'), 'wrong USB adapter')

    def cmd(self,c,timeout=8):
        tag=secrets.token_hex(6)
        begin='S'+tag
        end='X'+tag
        line="echo S''"+tag+"; ( "+c+" ); echo X''"+tag+"$?\r"
        require(len(line)<500,'command too long')
        self.s.write(line.encode())
        buf=b''
        until=time.monotonic()+timeout
        while time.monotonic()<until:
            buf+=self.s.read(self.s.in_waiting or 1)
            data=buf.replace(b'\r',b'').decode(errors='replace')
            m=re.search(begin+r'\n(.*?)'+end+r'(\d+)\n',data,re.S)
            if m:
                require(m[2]=='0','board refused command '+tag+' rc='+m[2])
                return m[1].strip()
        raise TimeoutError(tag)

    def status(self):
        self.check_usb()
        raw=base64.b64decode(self.cmd('dd if=/dev/mmcblk0 bs=512 count=1 2>/dev/null|openssl base64'))
        inf=self.cmd("cat /tmp/sysinfo/board_name;tr '\\000' '\\n' </proc/device-tree/compatible;cat /sys/block/mmcblk0/size /sys/block/mmcblk0/queue/logical_block_size /proc/sys/kernel/random/boot_id /tmp/ab-health;/usr/libexec/a1-fw status").splitlines()
        board,model,chip,cap,bs,bid,h,ab=inf
        require(model==board=='100ask,dshanpi-a1' and chip=='rockchip,rk3576','wrong board')
        cid,uuid=[r.split()[0] for r in self.cmd("for f in /sys/block/mmcblk0/device/cid /etc/a1-data/uuid;do tr -d '\\n' <$f|tr A-F a-f|sha256sum;done").splitlines()]
        ns=list(map(int,self.cmd('for i in 1 2 3 4;do cat /sys/class/block/mmcblk0p$i/start /sys/class/block/mmcblk0p$i/size;done').split()))
        require(len(ns)==8,'layout')
        ready=self.cmd('a1-data ready && echo ready || echo offline')=='ready'
        match=all(self.pair[k]==v for k,v in dict(cid_sha256=cid,data_uuid_sha256=uuid,
                  mbr_sha256=sha(raw),sectors=int(cap),sector_size=int(bs)).items())
        require(match,'pair mismatch')
        return dict(board=board,chip='RK3576',serial=self.port,baud=self.s.baudrate,
            device='mmcblk0',sector_size=int(bs),sectors=int(cap),boot_id=bid,
            cid_sha256=cid,data_uuid_sha256=uuid,mbr_hex=raw.hex(),status=ab,health=h,
            data_ready=ready,authorized=match,partitions={'p'+str(i+1):ns[i*2:i*2+2] for i in range(4)})

    def guard(self,x):
        s=self.status()
        for k in ('serial','baud','boot_id','cid_sha256','data_uuid_sha256'):
            require(s[k]==x[k],k)
        require(x['mbr_sha256']==sha(bytes.fromhex(s['mbr_hex'])),'mbr')
        a,b,t=s['status'].split()
        require(a==b==x['current']==x['confirmed'] and t=='-1' and {a,x['target']}=={'A','B'},'slot')
        require(s['health']=='healthy' and s['data_ready'],'health')
        for k in ('payload','sha256'):
            require(re.fullmatch('[0-9a-f]{64}',x[k]),k)
        self.cmd('test ! -e /etc/a1-network/pending && test ! -e /etc/a1-https/pending/ready && test -z "$(uci changes)" && test -z "$(ls /etc/a1-provision/setup-* 2>/dev/null)"')
        apps=set(self.cmd("docker ps --format '{{.Names}}'").split())
        require({'a1-files','a1-home','a1-jellyfin','a1-nextcloud'}<=apps,'apps')

    def upload(self,data,dest):
        pin=self.cmd('openssl x509 -in /etc/uhttpd.crt -outform DER | sha256sum').split()[0]
        require(pin==self.pair['tls_sha256'],'TLS pin mismatch')
        cn=http.client.HTTPSConnection(self.pair['host'],timeout=100,context=ssl.create_default_context())
        cn.connect()
        require(sha(cn.sock.getpeercert(binary_form=True))==pin,'wrong peer')
        def session(op,**kw):
            return self.cmd("ubus call session "+op+" '"+json.dumps(kw,separators=(',',':'))+"'")
        token=json.loads(session('create',timeout=180))['ubus_rpc_session']
        require(re.fullmatch('[0-9a-f]{32}',token),'session')
        try:
            session('grant',ubus_rpc_session=token,scope='cgi-io',objects=[['upload','*']])
            session('grant',ubus_rpc_session=token,scope='file',objects=[[dest,'write']])
            boundary=secrets.token_hex(24)
            def field(key):
                return '--'+boundary+'\r\nContent-Disposition: form-data; name="'+key+'"'
            prefix=(field('sessionid')+'\r\n\r\n'+token+'\r\n'+field('filename')+'\r\n\r\n'+dest+'\r\n'+field('filedata')+'; filename="a1.a1up"\r\nContent-Type: application/octet-stream\r\n\r\n').encode()
            body=prefix+data+('\r\n--'+boundary+'--\r\n').encode()
            cn.request('POST','/cgi-bin/cgi-upload',body=body,headers={'Content-Type':'multipart/form-data; boundary='+boundary})
            r=cn.getresponse()
            require(r.status==200 and int(json.loads(r.read()).get('size',-1))==len(data),'upload failed')
        finally:
            cn.close()
            session('destroy',ubus_rpc_session=token)

    def verify(self,path,expected):
        self.guard(expected)
        data=Path(path).read_bytes()
        require(len(data)==expected['size'] and sha(data)==expected['sha256'],'host file changed')
        d='/tmp/a1-upgrade'
        tmp=d+'/lynx-'+secrets.token_hex(8)
        self.cmd('umask 077; test ! -L '+d+' && mkdir -p '+d+' && chmod 700 '+d+' && test ! -L '+DEST)
        if self.cmd('if test -f '+DEST+';then sha256sum '+DEST+';else echo empty;fi').split()[0]!=expected['sha256']:
            self.cmd('test ! -e '+DEST)
            try:
                self.upload(data,tmp)
                self.cmd('exec 9>/var/lock/a1-fw.lock;flock -n 9 && test ! -e '+DEST+' && test "$(sha256sum '+tmp+'|cut -d" " -f1)" = '+expected['sha256']+' && mv '+tmp+' '+DEST,30)
            finally:
                self.cmd('rm -f '+tmp)
        payload,version=self.cmd('/usr/libexec/a1-fw verify '+DEST,120).split()
        info={'payload':payload,'version':version,'sha256':self.cmd('sha256sum '+DEST,30).split()[0]}
        require(all(expected[k]==v for k,v in info.items()),'board rejected capsule')
        self.pending=expected.copy()
        return info

    def apply(self,expected):
        require(self.pending==expected and self.grant is not None,'no live plan or grant')
        self.guard(expected)
        permit=json.loads(self.grant.read_text(encoding='utf8'))
        for k in ('cid_sha256','mbr_sha256','data_uuid_sha256','serial','boot_id','sha256','current','target'):
            require(permit[k]==expected[k],'grant '+k)
        require(time.time()<permit['expires'],'expired')
        require(self.cmd('test ! -L '+DEST+' && sha256sum '+DEST,30).split()[0]==expected['sha256'],'candidate changed')
        job=secrets.token_hex(12)
        root='/tmp/a1-provision'
        self.cmd('umask 077;test ! -L '+root+' && mkdir -p '+root+' && chmod 700 '+root+' && mkdir '+root+'/'+job)
        self.pending=None
        self.grant.rename(self.grant.with_suffix('.spent'))
        self.job = job
        result=self.cmd('cd '+root+'/'+job+' && /usr/libexec/a1-launch applyfw apply 0 0 '+expected['payload']+' '+job+' </dev/null >log 2>&1 && sleep 1 && cat state')
        require(result=='firmware','check job; no retries: '+result[:40])
        return {'accepted':True}
