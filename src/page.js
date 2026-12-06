(function(){
var d=document,w=d.getElementById('w'),P=__POLL__,et='__ETAG__',miss=0,tm=null;
function now(){return new Date().getTime()}
function x(m,u,h,b,cb){var r=new XMLHttpRequest();r.open(m,u,true);r.timeout=8000;for(var k in h)r.setRequestHeader(k,h[k]);r.onreadystatechange=function(){if(r.readyState==4&&cb)cb(r)};r.send(b)}
function beacon(o){x('POST','/perf',{'Content-Type':'text/plain'},JSON.stringify(o))}
function stale(s){w.className=s?'stale':''}
function poll(t0){clearTimeout(tm);var h={};if(et)h['If-None-Match']=et;
x('GET','/?frag=1',h,null,function(r){
if(r.status==200){var e=r.getResponseHeader('ETag');if(e)et=e;var g=d.getElementById('g'),t=d.createElement('div');t.innerHTML=r.responseText;var n=t.firstChild;if(n&&g)g.parentNode.replaceChild(n,g);miss=0;stale(0)}
else if(r.status==304){miss=0;stale(0)}
else if(++miss>=2)stale(1);
if(t0)beacon({tap_ms:now()-t0});
tm=setTimeout(function(){poll()},P)})}
d.addEventListener('submit',function(e){var f=e.target,t0=now();e.preventDefault();
var b=f.getElementsByTagName('button')[0];if(b){b.className+=' p';setTimeout(function(){b.className=b.className.replace(' p','')},250)}
var v=f.elements['value'];
x('POST',f.getAttribute('action'),{'Content-Type':'application/x-www-form-urlencoded','X-Hadrs-Fetch':'1'},v?'value='+encodeURIComponent(v.value):'',function(r){if(r.status==0&&++miss>=2)stale(1);poll(t0)})},false);
tm=setTimeout(function(){poll()},P);
setTimeout(function(){var p=window.performance&&performance.timing;if(p&&p.loadEventEnd)beacon({nav_ms:p.responseEnd-p.navigationStart,dcl_ms:p.domContentLoadedEventEnd-p.navigationStart,load_ms:p.loadEventEnd-p.navigationStart})},1500)
})();
