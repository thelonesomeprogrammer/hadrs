(function(){
var d=document,w=d.getElementById('w'),P=__POLL__,et='__ETAG__',miss=0,tm=null,seq=0,cur=null,last=null,down=0,pend=null;
function now(){return new Date().getTime()}
function x(m,u,h,b,cb){var r=new XMLHttpRequest();r.open(m,u,true);r.timeout=8000;for(var k in h)r.setRequestHeader(k,h[k]);r.onreadystatechange=function(){if(r.readyState==4&&cb)cb(r)};r.send(b);return r}
function beacon(o){x('POST','/perf',{'Content-Type':'text/plain'},JSON.stringify(o))}
function stale(s){w.className=s?'stale':''}
// Swap the grid only when it changed, and never under a finger: a swap mid-press drops the tap.
function apply(s){if(s===last){pend=null;return}if(down){pend=s;return}pend=null;last=s;
var g=d.getElementById('g'),t=d.createElement('div');t.innerHTML=s;var n=t.firstChild;if(n&&g)g.parentNode.replaceChild(n,g)}
function press(){down=1}
function release(){down=0;if(pend!==null)setTimeout(function(){if(!down&&pend!==null)apply(pend)},400)}
// One poll at a time: a newer poll aborts the older one and only its answer is used.
// After a tap the server holds the poll (wait=) until the grid changes, so the new state shows at once.
function poll(t0){clearTimeout(tm);var my=++seq,h={};if(cur)cur.abort();if(et)h['If-None-Match']=et;
cur=x('GET','/?frag=1'+(t0?'&wait=1500':''),h,null,function(r){if(my!=seq)return;cur=null;
if(r.status==200){var e=r.getResponseHeader('ETag');if(e)et=e;apply(r.responseText);miss=0;stale(0)}
else if(r.status==304){miss=0;stale(0)}
else if(++miss>=2)stale(1);
if(t0)beacon({tap_ms:now()-t0,changed:r.status==200?1:0});
tm=setTimeout(function(){poll()},P)})}
d.addEventListener('touchstart',press,true);d.addEventListener('mousedown',press,true);
d.addEventListener('touchend',release,true);d.addEventListener('touchcancel',release,true);d.addEventListener('mouseup',release,true);
d.addEventListener('submit',function(e){var f=e.target,t0=now();e.preventDefault();
var b=f.getElementsByTagName('button')[0];if(b){b.className+=' p';setTimeout(function(){b.className=b.className.replace(' p','')},250)}
var v=f.elements['value'];
x('POST',f.getAttribute('action'),{'Content-Type':'application/x-www-form-urlencoded','X-Hadrs-Fetch':'1'},v?'value='+encodeURIComponent(v.value):'',function(r){if(r.status==0&&++miss>=2)stale(1);poll(t0)})},false);
tm=setTimeout(function(){poll()},P);
setTimeout(function(){var p=window.performance&&performance.timing;if(p&&p.loadEventEnd)beacon({nav_ms:p.responseEnd-p.navigationStart,dcl_ms:p.domContentLoadedEventEnd-p.navigationStart,load_ms:p.loadEventEnd-p.navigationStart})},1500)
})();
