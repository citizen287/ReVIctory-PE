/* Test the patched Wine source directly, without a title or Wine client. */
#include "server/mapping.c"
#include <time.h>
#include <stdint.h>
struct thread *current;
unsigned int global_error;
void release_object(void *p) { assert(!"test views must own no external object"); }
static struct memory_view *linear(struct process *p, client_ptr_t addr, int exact)
{
    struct memory_view *v;
    LIST_FOR_EACH_ENTRY(v, &p->views, struct memory_view, entry)
        if (exact ? v->base == addr : addr >= v->base && addr - v->base < v->size) return v;
    return NULL;
}
int main(void)
{
    struct process p = {0};
    const unsigned count = 60000;
    struct memory_view **views = calloc(count, sizeof(*views));
    list_init(&p.views);
    p.views_tree.compare = compare_memory_views;
    host_page_mask = 4095;
    for (unsigned i=0; i<count; ++i)
    {
        struct memory_view *v = calloc(1,sizeof(*v));
        v->base = 0x100000000ull + (client_ptr_t)i * 0x20000;
        v->size = 0x10000;
        v->process = &p;
        assert(!rb_put(&p.views_tree, &v->base, &v->rb_entry));
        list_add_tail(&p.views, &v->entry);
        views[i] = v;
    }
    unsigned long long state=17;
    for (unsigned i=0; i<10000; ++i)
    {
        state=state*6364136223846793005ull+1;
        client_ptr_t addr=0x100000000ull + ((state>>16) % (count*0x20000ull));
        assert(find_mapped_addr(&p,addr)==linear(&p,addr,0));
        assert(find_mapped_view(&p,addr)==linear(&p,addr,1));
        client_ptr_t base=addr & ~0xfffull;
        int expected=1;
        struct memory_view *v;
        LIST_FOR_EACH_ENTRY(v,&p.views,struct memory_view,entry)
            if(v->base<base+0x1000 && v->base+v->size>base) { expected=0;break; }
        assert(is_valid_view_addr(&p,base,0x1000)==expected);
    }
    assert(!is_valid_view_addr(&p,0x100000001ull,4096));
    assert(!is_valid_view_addr(&p,0x100000000ull,0));
    assert(!is_valid_view_addr(&p,~0xfffull,0x2000));
    struct timespec t0,t1;
    volatile uintptr_t sink=0;
    for(int tree=0;tree<2;++tree)
    {
        clock_gettime(CLOCK_MONOTONIC,&t0);
        for(unsigned j=0;j<2000;++j)
        {
            client_ptr_t addr=0x100000000ull+((client_ptr_t)(j*3571u % count))*0x20000;
            sink ^= (uintptr_t)(tree ? find_mapped_view(&p,addr) : linear(&p,addr,1));
        }
        clock_gettime(CLOCK_MONOTONIC,&t1);
        printf("2000 exact lookups in 60000 views (%s): %.3f ms\n",tree?"tree":"list",(t1.tv_sec-t0.tv_sec)*1000.0+(t1.tv_nsec-t0.tv_nsec)/1000000.0);
    }
    (void)sink;
    for (unsigned i=0; i<count; i+=2) { free_memory_view(views[i]); views[i]=NULL; }
    for (unsigned i=0; i<count; ++i)
    {
        client_ptr_t base=0x100000000ull+(client_ptr_t)i*0x20000;
        assert(find_mapped_view(&p,base)==views[i]);
        assert(find_mapped_addr(&p,base+0xffff)==views[i]);
        assert(is_valid_view_addr(&p,base,0x10000)==(views[i]==NULL));
    }
    free_mapped_views(&p);
    assert(!p.views_tree.root && list_empty(&p.views));
    assert(!find_mapped_view(&p,0x100000000ull));
    free(views);
    puts("PASS: 60,000 views; lookup, overlap, deletion, cleanup and edge cases match the linear reference");
    return 0;
}
